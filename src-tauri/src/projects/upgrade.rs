//! Versioned workspace activation. The entire directory changes in one rename,
//! so an older executable can always open its original, unmodified workspace.
use super::*;

const CURRENT: &str = "workspace-v5";
const DIRECTORY: &str = "directory.sqlite3";
const PROJECT: &str = "prospecting.sqlite3";

fn invalid(reason: &str) -> AppError {
    AppError::Message(format!(
        "Workspace upgrade stopped. {reason} Previous data is unchanged."
    ))
}

// Hold a SQLite lock for this instance, also on platforms without flock.
// Closing the connection releases the lock after a graceful exit or crash.
pub(super) fn activate(base: &Path) -> AppResult<(PathBuf, Connection)> {
    private_storage::directory(base)?;
    let lock = base.join("workspace-lock.sqlite3");
    private_storage::database(&lock)?;
    let lease = Connection::open(lock)?;
    lease.busy_timeout(std::time::Duration::ZERO)?;
    lease
        .execute_batch("BEGIN EXCLUSIVE")
        .map_err(|_| invalid("Close other copies of Prospector and try again."))?;
    let root = base.join(CURRENT);
    if root.try_exists()? {
        private_storage::directory(&root)?;
        if !root.join(DIRECTORY).is_file() {
            return Err(invalid(
                "The active workspace is missing its project directory.",
            ));
        }
        // Opening a missing SQLite path silently creates an empty database.
        // Refuse that replacement when the catalog still refers to a project.
        private_storage::existing_database(&root.join(DIRECTORY))?;
        private_storage::directory(&root.join("projects"))?;
        for id in projects(&readonly(&root.join(DIRECTORY))?)? {
            let path = project_path(&root, &id)?;
            if !path.is_file() {
                return Err(invalid(
                    "A project database is missing. Restore the workspace from backup.",
                ));
            }
            private_storage::directory(&root.join("projects").join(id))?;
            private_storage::existing_database(&path)?;
        }
        return Ok((root, lease));
    }
    let staging = base.join(format!("upgrade-{}", Uuid::new_v4()));
    let available = available_space(base);
    fs::create_dir(&staging)?;
    private_storage::directory(&staging)?;
    let mut previous = base.join("workspace-v4");
    if !previous.try_exists()? {
        previous = base.join("workspace-v3");
    }
    let source = if previous.try_exists()? {
        if !previous.join(DIRECTORY).is_file() {
            return Err(invalid("The previous workspace has no catalog."));
        }
        previous.as_path()
    } else {
        base
    };
    let result = stage(source, &staging, available).and_then(|_| {
        fs::rename(&staging, &root)?;
        Ok(())
    });
    if let Err(error) = result {
        // Only the temporary directory created by this attempt is ours.
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    Ok((root, lease))
}

#[cfg(unix)]
pub(crate) fn available_space(base: &Path) -> Option<u64> {
    let out = std::process::Command::new("/bin/df")
        .env("LC_ALL", "C")
        .args(["-Pk"])
        .arg(base)
        .output()
        .ok()?;
    let output = String::from_utf8(out.stdout).ok()?;
    // POSIX df -Pk: filesystem, blocks, used, available, capacity, mount.
    output
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}
#[cfg(not(unix))]
pub(crate) fn available_space(_: &Path) -> Option<u64> {
    // Every write and the final rename remain fallible on all platforms.
    None
}

fn readonly(path: &Path) -> AppResult<Connection> {
    Ok(Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

fn projects(c: &Connection) -> AppResult<Vec<String>> {
    let mut stmt = c.prepare("SELECT id FROM projects ORDER BY id")?;
    let ids = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if !ids.iter().any(|id| id == "default") {
        return Err(invalid("The project directory has no default project."));
    }
    Ok(ids)
}

fn project_path(root: &Path, id: &str) -> AppResult<PathBuf> {
    if id != "default" && Uuid::parse_str(id).is_err() {
        return Err(invalid("Invalid project ID in the workspace directory."));
    }
    Ok(root.join("projects").join(id).join(PROJECT))
}

fn check(c: &Connection) -> AppResult<()> {
    if c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || c.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(invalid("The workspace integrity check failed."));
    }
    Ok(())
}

struct Source {
    database: Connection,
    revision: i64,
    target: PathBuf,
}
impl Source {
    fn open(path: &Path, target: PathBuf) -> AppResult<Self> {
        let database = readonly(path)?;
        let revision = database.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        Ok(Self {
            database,
            revision,
            target,
        })
    }
    fn size(&self) -> AppResult<u64> {
        Ok(self.database.query_row(
            "SELECT page_count * page_size FROM pragma_page_count,pragma_page_size",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }
    fn copy(&self) -> AppResult<()> {
        let source = &self.database;
        if let Some(parent) = self.target.parent() {
            private_storage::directory(parent)?;
        }
        // SQLite copies committed WAL content and handles page boundaries.
        private_storage::database(&self.target)?;
        source.execute("VACUUM INTO ?1", [self.target.to_string_lossy()])?;
        let dest = readonly(&self.target)?;
        check(&dest)?;
        let mut stmt = source.prepare(
            "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        )?;
        for name in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let name = name?.replace('"', "\"\"");
            let sql = format!("SELECT count(*) FROM \"{name}\"");
            let count = |c: &Connection| c.query_row(&sql, [], |r| r.get::<_, i64>(0));
            if count(source)? != count(&dest)? {
                return Err(invalid("Snapshot row count changed."));
            }
        }
        Ok(())
    }
    fn verify_unchanged(&self) -> AppResult<()> {
        let version: i64 = self
            .database
            .query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if self.revision != version {
            return Err(invalid(
                "A project changed during migration. Quit the older app and retry.",
            ));
        }
        Ok(())
    }
}

pub(super) fn stage(base: &Path, staging: &Path, available: Option<u64>) -> AppResult<()> {
    let mut sources = Vec::new();
    let index = base.join(DIRECTORY);
    let ids = if index.try_exists()? {
        let source = Source::open(&index, staging.join(DIRECTORY))?;
        let ids = projects(&source.database)?;
        sources.push(source);
        ids
    } else {
        if base.join("projects").try_exists()? {
            return Err(invalid("The existing projects directory has no catalog."));
        }
        vec!["default".to_owned()]
    };
    for id in &ids {
        let mut path = project_path(base, id)?;
        if !path.try_exists()? && id == "default" {
            path = base.join(PROJECT);
        }
        if path.try_exists()? {
            sources.push(Source::open(&path, project_path(staging, id)?)?);
        } else if index.try_exists()? {
            return Err(invalid("The catalog references a missing project."));
        }
    }
    if let Some(free) = available {
        let mut needed = 16_u64 * 1024 * 1024;
        for source in &sources {
            needed = needed.saturating_add(source.size()?.saturating_mul(2));
        }
        if free < needed {
            return Err(invalid(&format!(
                "Free at least {} MiB to stage a verified copy.",
                needed.div_ceil(1024 * 1024)
            )));
        }
    }
    for source in &sources {
        source.copy()?;
    }
    let directory = catalog(staging)?;
    for id in ids {
        let project = open_project(staging, &id)?;
        check(&project)?;
        project.execute_batch("PRAGMA main.wal_checkpoint(TRUNCATE);")?;
    }
    check(&directory)?;
    directory.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    for source in &sources {
        source.verify_unchanged()?;
    }
    Ok(())
}
