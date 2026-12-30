//! The window selects a project by id on each IPC request. Background tasks receive
//! the resolved handle by value, never a pointer to a mutable "current project".
use crate::{
    db,
    error::{AppError, AppResult},
    private_storage, AppState,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{
    ipc::{CommandArg, CommandItem, InvokeBody, InvokeError},
    Manager, Runtime, State,
};
use uuid::Uuid;

mod upgrade;
pub(crate) use upgrade::available_space;

#[derive(Clone, Serialize)]
pub(crate) struct ProjectInfo {
    pub id: String,
    pub name: String,
}
pub(crate) struct Workspace {
    _lease: Mutex<Connection>,
    root: PathBuf,
    active: Mutex<BTreeMap<String, (ProjectInfo, AppState)>>,
}
pub(crate) struct Project(AppState);
impl Deref for Project {
    type Target = AppState;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Project {
    pub fn inner(&self) -> &AppState {
        &self.0
    }
}
impl<'a, R: Runtime> CommandArg<'a, R> for Project {
    fn from_command(command: CommandItem<'a, R>) -> Result<Self, InvokeError> {
        let id = match command.message.payload() {
            InvokeBody::Json(v) => v.get("projectId").and_then(|id| id.as_str()),
            _ => None,
        }
        .ok_or_else(|| InvokeError::from("Select a project first."))?;
        let workspace = command.message.webview_ref().state::<Workspace>();
        workspace.get(id).map(Self).map_err(Into::into)
    }
}

fn catalog(root: &Path) -> AppResult<Connection> {
    private_storage::directory(root)?;
    let path = root.join("directory.sqlite3");
    private_storage::database(&path)?;
    let c = Connection::open(path)?;
    c.execute_batch("PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS projects(id TEXT PRIMARY KEY,name TEXT COLLATE NOCASE UNIQUE NOT NULL);
        INSERT OR IGNORE INTO projects VALUES ('default','My first project');
        CREATE TABLE IF NOT EXISTS contact_flags(identity TEXT NOT NULL,project TEXT NOT NULL,account TEXT NOT NULL,
            blocked INTEGER NOT NULL,contacted INTEGER NOT NULL, PRIMARY KEY(project,account,identity));
        CREATE INDEX IF NOT EXISTS by_business ON contact_flags(identity);
        CREATE TABLE IF NOT EXISTS pages(identity TEXT,url TEXT,final_url TEXT,title TEXT,body TEXT,links TEXT,
            etag TEXT,modified TEXT,technologies TEXT,confirmed TEXT,form TEXT,owner TEXT,
            PRIMARY KEY(identity,url));
        DELETE FROM pages WHERE julianday(confirmed)<julianday('now','-7 days');")?;
    // Keep the same five columns for rollback. Older catalogs allowed only
    // one identity (a domain) per account. Copy those restrictions atomically.
    if c.query_row(
        "SELECT pk=0 FROM pragma_table_info('contact_flags') WHERE name='identity'",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        let tx = c.unchecked_transaction()?;
        tx.execute_batch("CREATE TABLE contact_flags_v2(
            identity TEXT NOT NULL,project TEXT NOT NULL,account TEXT NOT NULL,
            blocked INTEGER NOT NULL,contacted INTEGER NOT NULL,PRIMARY KEY(project,account,identity));
            INSERT INTO contact_flags_v2 SELECT * FROM contact_flags;
            DROP TABLE contact_flags;
            ALTER TABLE contact_flags_v2 RENAME TO contact_flags;
            CREATE INDEX by_business ON contact_flags(identity);")?;
        tx.commit()?;
    }
    c.execute_batch("CREATE INDEX IF NOT EXISTS by_blocked_business ON contact_flags(identity) WHERE blocked=1;")?;
    Ok(c)
}

/// A consistent SQLite snapshot (including the WAL) keeps the old executable
/// usable. Never migrate the original store or overwrite a newer project file.
fn open_project(root: &Path, id: &str) -> AppResult<Connection> {
    if id != "default" && Uuid::parse_str(id).is_err() {
        return Err(AppError::Message("Invalid project id.".into()));
    }
    let folder = root.join("projects").join(id);
    private_storage::directory(&root.join("projects"))?;
    private_storage::directory(&folder)?;
    let path = folder.join("prospecting.sqlite3");
    let legacy = root.join("prospecting.sqlite3");
    if id == "default" && !path.exists() && legacy.is_file() {
        let staging = folder.join(format!("migrate-{}.sqlite3", Uuid::new_v4()));
        let source =
            Connection::open_with_flags(&legacy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        private_storage::database(&staging)?;
        source.execute("VACUUM INTO ?1", [staging.to_string_lossy()])?;
        let copy = db::open(&staging)?;
        let integrity: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if integrity != "ok" {
            return Err(AppError::Message(
                "The migrated database failed its integrity check.".into(),
            ));
        }
        for table in [
            "accounts",
            "search_runs",
            "evidence",
            "outcomes",
            "draft_artifacts",
        ] {
            let sql = format!("SELECT count(*) FROM {table}");
            let count = |c: &Connection| c.query_row(&sql, [], |r| r.get::<_, i64>(0));
            if count(&source)? != count(&copy)? {
                return Err(AppError::Message(format!(
                    "Migration count changed for {table}."
                )));
            }
        }
        copy.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        drop(copy);
        fs::rename(staging, &path)?;
    }
    let c = db::open(&path)?;
    use rusqlite::functions::FunctionFlags;
    c.create_scalar_function(
        "domain_digest",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
        |ctx| Ok(digest(&ctx.get::<String>(0)?)),
    )?;
    c.create_scalar_function(
        "route_digest",
        5,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
        |ctx| {
            Ok(trusted_route(
                &ctx.get::<String>(0)?,
                &ctx.get::<String>(1)?,
                &ctx.get::<String>(2)?,
                &ctx.get::<String>(3)?,
                ctx.get::<Option<String>>(4)?.as_deref(),
            ))
        },
    )?;
    c.create_scalar_function(
        "website_digest",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .and_then(|url| db::normalize_domain(&url))
                .map(|domain| digest(&domain)))
        },
    )?;
    if has_verification(&c)? {
        c.execute_batch("CREATE INDEX IF NOT EXISTS history_by_account ON operator_history(account_id,operator_id)")?;
    }
    c.execute(
        "ATTACH DATABASE ?1 AS shared",
        [root.join("directory.sqlite3").to_string_lossy()],
    )?;
    c.execute_batch("CREATE TEMP TABLE current_project(id TEXT NOT NULL);")?;
    c.execute("INSERT INTO current_project VALUES(?1)", [id])?;
    db::recover_interrupted_jobs(&c)?;
    sync_flags(&c)?;
    Ok(c)
}
impl Workspace {
    pub fn new(root: PathBuf, template: AppState) -> AppResult<Self> {
        let (root, lease) = upgrade::activate(&root)?;
        let c = catalog(&root)?;
        let mut map = BTreeMap::new();
        let mut stmt = c.prepare("SELECT id,name FROM projects")?;
        for item in stmt.query_map([], |r| {
            Ok(ProjectInfo {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })? {
            let info = item?;
            let mut state = template.clone();
            state.database = Arc::new(Mutex::new(open_project(&root, &info.id)?));
            state.project_id = info.id.clone();
            map.insert(info.id.clone(), (info, state));
        }
        Ok(Self {
            _lease: Mutex::new(lease),
            root,
            active: Mutex::new(map),
        })
    }
    fn entries(
        &self,
    ) -> AppResult<std::sync::MutexGuard<'_, BTreeMap<String, (ProjectInfo, AppState)>>> {
        self.active
            .lock()
            .map_err(|_| AppError::Message("The project directory is busy.".into()))
    }
    pub fn get(&self, id: &str) -> AppResult<AppState> {
        self.entries()?
            .get(id)
            .map(|(_, s)| s.clone())
            .ok_or_else(|| AppError::Message("Project not found.".into()))
    }
    pub fn states(&self) -> AppResult<Vec<AppState>> {
        Ok(self.entries()?.values().map(|(_, s)| s.clone()).collect())
    }
    pub fn list(&self) -> AppResult<Vec<ProjectInfo>> {
        Ok(self.entries()?.values().map(|(p, _)| p.clone()).collect())
    }
    fn save(&self, id: Option<String>, name: String) -> AppResult<ProjectInfo> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 72 || name.chars().any(char::is_control) {
            return Err(AppError::Message(
                "Use a project name of 1–72 characters.".into(),
            ));
        }
        let mut state = self.get(id.as_deref().unwrap_or("default"))?;
        let mut entries = self.entries()?;
        if entries
            .values()
            .any(|(i, _)| i.name.eq_ignore_ascii_case(&name) && Some(&i.id) != id.as_ref())
        {
            return Err(AppError::Message(
                "That project name is already in use.".into(),
            ));
        }
        let creating = id.is_none();
        let info = ProjectInfo {
            id: id.unwrap_or_else(|| Uuid::new_v4().to_string()),
            name,
        };
        if creating {
            state.project_id = info.id.clone();
            state.database = Arc::new(Mutex::new(open_project(&self.root, &info.id)?));
        }
        catalog(&self.root)?.execute("INSERT INTO projects(id,name) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET name=excluded.name",params![info.id,info.name])?;
        entries.insert(info.id.clone(), (info.clone(), state));
        Ok(info)
    }
}
#[tauri::command]
pub(crate) fn list_projects(workspace: State<'_, Workspace>) -> AppResult<Vec<ProjectInfo>> {
    workspace.list()
}
#[tauri::command]
pub(crate) fn save_project(
    workspace: State<'_, Workspace>,
    id: Option<String>,
    name: String,
) -> AppResult<ProjectInfo> {
    workspace.save(id, name)
}

pub(crate) fn attached(c: &Connection) -> AppResult<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_database_list WHERE name='shared')",
        [],
        |r| r.get(0),
    )?)
}
fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.trim().to_lowercase().as_bytes()))
}
fn page_identity(c: &Connection, id: &str) -> AppResult<Option<String>> {
    let Some((domain, name, location, site)) = c
        .query_row(
            "SELECT domain,name,location,website_url FROM accounts WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let Some(domain) = domain.or_else(|| site.as_deref().and_then(db::normalize_domain)) else {
        return Ok(None);
    };
    // Only published facts about the same branch can cross the project boundary.
    let Some(location) = location.filter(|v| !v.trim().is_empty()) else {
        return Ok(None);
    };
    Ok(Some(digest(&format!(
        "{domain}|{name}|{location}|{}",
        site.unwrap_or_default()
    ))))
}
// The authority identifier is scoped to its issuer. A provisional brand,
// account UUID or raw imported contact must never become a shared identity.
// Keep historical citations for *restrictions only*, even after a retraction.
fn trusted_route(
    value: &str,
    kind: &str,
    source: &str,
    flags: &str,
    domain: Option<&str>,
) -> Option<String> {
    let url = db::normalize_public_url(source)?;
    let normalized = if kind == "verified_phone_record" {
        let phone = db::normalize_us_phone(value)?;
        let flags: Vec<String> = serde_json::from_str(flags).ok()?;
        let field = |key: &str| {
            flags
                .iter()
                .find_map(|s| s.strip_prefix(key))
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("unknown"))
        };
        field("origin=")?;
        field("operator=")?;
        field("location=")?;
        if db::normalize_us_phone(field("phone=")?)? != phone {
            return None;
        }
        phone
    } else {
        if !matches!(
            kind,
            "contact_record"
                | "company_page"
                | "contact_page"
                | "leadership_page"
                | "careers_page"
                | "company_news"
        ) {
            return None;
        }
        let domain = domain?;
        if db::normalize_domain(&url)? != domain {
            return None;
        }
        if value.contains('@') {
            let email = db::normalize_email(value)?;
            let (_, host) = email.split_once('@')?;
            if host != domain && !host.ends_with(&format!(".{domain}")) {
                return None;
            }
            email
        } else {
            db::normalize_us_phone(value)?
        }
    };
    Some(digest(&format!("route:{normalized}")))
}

fn has_verification(c: &Connection) -> AppResult<bool> {
    Ok(c.query_row(
        "SELECT count(*)=3 FROM main.sqlite_schema WHERE type='table' AND name IN
        ('operator_decisions','operator_history','contact_observations')",
        [],
        |r| r.get(0),
    )?)
}

// The correlated version runs inside the results query where a.id is the
// account. The bound version is used by detail and sync. Older projects with
// no operator tables retain their existing domain restrictions.
pub(crate) fn restriction_keys(c: &Connection) -> AppResult<String> {
    key_query(c, "a.id")
}
fn key_query(c: &Connection, owner: &str) -> AppResult<String> {
    let mut keys = format!(
        "SELECT CASE WHEN k.domain IS NOT NULL THEN domain_digest(k.domain)
        ELSE website_digest(k.website_url) END AS identity FROM accounts k WHERE k.id={owner}"
    );
    if has_verification(c)? {
        keys.push_str(&format!(" UNION ALL SELECT domain_digest('operator:'||od.operator_id)
                FROM operator_decisions od WHERE od.account_id={owner} AND od.state='confirmed' AND od.operator_id GLOB 'org:?*:?*'
            UNION ALL SELECT domain_digest('operator:'||oh.operator_id)
                FROM operator_history oh WHERE oh.account_id={owner} AND oh.state='confirmed' AND oh.operator_id GLOB 'org:?*:?*'
            UNION ALL SELECT route_digest(co.value,e.source_kind,e.source_url,e.quality_flags,k.domain)
                FROM contact_observations co JOIN evidence e ON e.id=co.evidence_id AND e.account_id=co.account_id
                JOIN accounts k ON k.id=co.account_id WHERE co.account_id={owner}"));
    }
    Ok(keys)
}

pub fn sync_flags(c: &Connection) -> AppResult<()> {
    if !attached(c)? {
        return Ok(());
    }
    let tx = c.unchecked_transaction()?;
    // An explicit unblock clears the block but does not erase the prior
    // contact warning. Losing a website or citation cannot silently unblock.
    tx.execute("DELETE FROM shared.contact_flags WHERE project=(SELECT id FROM current_project)
        AND account NOT IN (SELECT account_id FROM suppressions UNION SELECT account_id FROM outcomes
          WHERE outcome IN ('contacted','replied','meeting'))",[])?;
    let keys = key_query(&tx, "?1")?;
    let mut stmt=tx.prepare("SELECT id,EXISTS(SELECT 1 FROM suppressions WHERE account_id=a.id),
        EXISTS(SELECT 1 FROM outcomes WHERE account_id=a.id AND outcome IN ('contacted','replied','meeting'))
        FROM accounts a WHERE id IN (SELECT account_id FROM suppressions UNION SELECT account_id FROM outcomes
          WHERE outcome IN ('contacted','replied','meeting'))")?;
    let mut insert = tx.prepare(&format!(
        "INSERT OR IGNORE INTO shared.contact_flags
        SELECT identity,(SELECT id FROM current_project),?1,?2,?3 FROM ({keys})
        WHERE identity IS NOT NULL"
    ))?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, bool>(2)?,
        ))
    })? {
        let (id, blocked, contacted) = row?;
        tx.execute("UPDATE shared.contact_flags SET blocked=?2,contacted=?3 WHERE project=(SELECT id FROM current_project) AND account=?1",params![id,blocked,contacted])?;
        insert.execute(params![id, blocked, contacted])?;
    }
    drop(insert);
    drop(stmt);
    tx.commit()?;
    Ok(())
}

fn flags(c: &Connection, id: &str) -> AppResult<(bool, bool)> {
    if !attached(c)?
        || !c
            .prepare_cached("SELECT 1 FROM shared.contact_flags LIMIT 1")?
            .exists([])?
    {
        return Ok((false, false));
    }
    let keys = key_query(c, "?1")?;
    Ok(c.prepare_cached(&format!(
        "SELECT COALESCE(MAX(sf.blocked),0),COALESCE(MAX(sf.contacted),0)
        FROM shared.contact_flags sf WHERE sf.identity IN ({keys})
        AND (sf.project!=(SELECT id FROM current_project) OR sf.account!=?1)"
    ))?
    .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
}
pub fn blocked_elsewhere(c: &Connection, id: &str) -> AppResult<bool> {
    Ok(flags(c, id)?.0)
}
pub fn previous_contact(c: &Connection, id: &str) -> AppResult<bool> {
    Ok(flags(c, id)?.1)
}

// Reuse sanitized public pages, then extract contacts and signals again under
// the receiving project's own rules. Never pool user imports or model output.
pub fn share_page(c: &Connection, id: &str, url: &str) -> AppResult<()> {
    if !attached(c)? {
        return Ok(());
    }
    if let Some(key) = page_identity(c, id)? {
        c.execute("INSERT OR REPLACE INTO shared.pages
            SELECT ?1,url,final_url,title,text,links_json,etag,modified_at,technologies_json,fetched_at,tv_form,(SELECT id FROM current_project)
            FROM page_cache WHERE account_id=?2 AND url=?3",params![key,id,url])?;
    }
    Ok(())
}
pub fn reuse_page(c: &Connection, id: &str, url: &str) -> AppResult<()> {
    if !attached(c)? {
        return Ok(());
    }
    if let Some(key) = page_identity(c, id)? {
        c.execute("INSERT INTO page_cache(account_id,url,final_url,title,text,links_json,etag,modified_at,technologies_json,fetched_at,tv_form)
            SELECT ?1,url,final_url,title,body,links,etag,modified,technologies,confirmed,form FROM shared.pages
            WHERE identity=?2 AND url=?3 AND julianday(confirmed)>julianday('now','-1 day')
            ON CONFLICT(account_id,url) DO UPDATE SET text=excluded.text,title=excluded.title,final_url=excluded.final_url,
            links_json=excluded.links_json,etag=excluded.etag,modified_at=excluded.modified_at,technologies_json=excluded.technologies_json,
            tv_form=excluded.tv_form,fetched_at=excluded.fetched_at WHERE excluded.fetched_at>page_cache.fetched_at",params![id,key,url])?;
    }
    Ok(())
}
pub fn clear_shared(c: &Connection) -> AppResult<()> {
    c.execute(
        "DELETE FROM shared.pages WHERE owner=(SELECT id FROM current_project)",
        [],
    )?;
    sync_flags(c)
}

#[cfg(test)]
mod tests;
