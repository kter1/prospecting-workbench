//! Restrict app-owned data, including stores created by earlier versions.
//! Never change permissions on the parent of the application or on imports.
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{fs, io, path::Path};

fn protect(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !(if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    }) {
        return Err(io::Error::other(
            "Unexpected link or file type in private storage",
        ));
    }
    #[cfg(unix)]
    {
        if !directory && meta.nlink() != 1 {
            return Err(io::Error::other("Linked database files are unsupported"));
        }
        let mode = if directory { 0o700 } else { 0o600 };
        if meta.mode() & 0o7777 != mode {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

pub fn directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(path)?;
    protect(path, true)
}

fn new_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.create_new(true).write(true).open(path)
}

pub fn existing_database(path: &Path) -> io::Result<()> {
    // Opening and then closing an existing file could release SQLite's locks.
    protect(path, false)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match protect(Path::new(&name), false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            result => result?,
        }
    }
    Ok(())
}

pub fn database(path: &Path) -> io::Result<()> {
    if path == Path::new(":memory:") {
        return Ok(());
    }
    match new_file(path) {
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    existing_database(path)
}

// Use exclusive creation and remove unfinished exports even on errors.
pub fn export(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> crate::AppResult<()>,
) -> crate::AppResult<()> {
    let mut file = new_file(path)?;
    let result = write(&mut file).and_then(|()| Ok(file.sync_all()?));
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().mode() & 0o777
    }
    #[test]
    fn restricts_existing_stores_and_new_sqlite_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("projects");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        directory(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        let db = dir.join("data");
        let _connection = crate::db::open(&db).unwrap();
        for name in ["data", "data-wal", "data-shm"] {
            let path = dir.join(name);
            assert_eq!(mode(&path), 0o600);
            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        database(&db).unwrap();
        for name in ["data", "data-wal", "data-shm"] {
            assert_eq!(mode(&dir.join(name)), 0o600);
        }
    }
    #[test]
    fn no_follow_no_overwrite_and_cleanup_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("diagnostics.json");
        assert!(export(&file, |_| Err(io::Error::other("interrupted").into())).is_err());
        assert!(!file.exists());
        export(&file, |f| Ok(f.write_all(b"data")?)).unwrap();
        assert_eq!(mode(&file), 0o600);
        assert!(export(&file, |_| Ok(())).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"data");
        let link = tmp.path().join("link");
        symlink(&file, &link).unwrap();
        assert!(database(&link).is_err());
        assert!(directory(&link).is_err());
        let other = tmp.path().join("other");
        fs::hard_link(&file, &other).unwrap();
        assert!(database(&other).is_err());
    }
}
