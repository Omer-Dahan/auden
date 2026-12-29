//! Backup and restore of the database files. A copy is always taken with `VACUUM INTO`, which
//! reads one consistent snapshot, including what is still only in the WAL.

use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;
use rusqlite::{Connection, OpenFlags};

use crate::private_file::create_private;
use crate::{BusinessDb, MIGRATIONS, StoreError, book, legacy, read_version};

/// The files written by one backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub registry: PathBuf,
    pub book: PathBuf,
}

/// Copies the registry at `registry` and the book of `number` into a new directory under `into`,
/// named after the local date and time. Nothing is created or overwritten on the source side
/// beyond pending migrations.
pub fn create_backup(
    registry: &Path,
    number: &BusinessNumber,
    into: &Path,
) -> Result<Backup, StoreError> {
    require_file(&legacy::registry_path(registry))?;
    let db = BusinessDb::open(registry)?;
    let book_path = db.book_path(number)?;
    require_file(&book_path)?;
    let book = db.open_book(number)?;

    let stamp: String = db.connection().query_row(
        "SELECT strftime('%Y-%m-%d_%H%M%S', 'now', 'localtime')",
        [],
        |row| row.get(0),
    )?;
    std::fs::create_dir_all(into)?;
    let dir = into.join(stamp);
    // Fails on an existing directory, so an earlier backup is never written over.
    std::fs::create_dir(&dir)?;
    // The layout matches the live one, so the backup directory can be opened as it is.
    std::fs::create_dir(dir.join("books"))?;
    let backup = Backup {
        registry: dir.join("auden.db"),
        book: dir.join("books").join(format!("{number}.auden.db")),
    };
    snapshot(db.connection(), &backup.registry)?;
    snapshot(book.connection(), &backup.book)?;
    Ok(backup)
}

/// Restores a registry or book backup to `target`, which must not exist yet. The backup is
/// refused if it is damaged or was written by a newer schema.
pub fn restore_backup(file: &Path, target: &Path) -> Result<(), StoreError> {
    require_file(file)?;
    // A leftover journal next to the target would be replayed into the restored database.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = target.as_os_str().to_owned();
        path.push(suffix);
        if Path::new(&path).exists() {
            return Err(StoreError::TargetExists(path.into()));
        }
    }
    let source = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    check(&source, file)?;
    snapshot(&source, target)
}

fn check(conn: &Connection, file: &Path) -> Result<(), StoreError> {
    let corrupt = || StoreError::BackupCorrupt(file.to_owned());
    let verdict: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|_| corrupt())?;
    if verdict != "ok" {
        return Err(corrupt());
    }
    let found = read_version(conn).map_err(|_| StoreError::NotABackup(file.to_owned()))?;
    // Only the registry has a list of businesses; each kind has a migration chain of its own.
    let is_registry: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'business')",
        [],
        |row| row.get(0),
    )?;
    let migrations = if is_registry {
        MIGRATIONS
    } else {
        book::MIGRATIONS
    };
    let supported = migrations.last().map_or(0, |&(version, _)| version);
    if found == 0 {
        return Err(StoreError::NotABackup(file.to_owned()));
    }
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    Ok(())
}

fn snapshot(conn: &Connection, target: &Path) -> Result<(), StoreError> {
    let path = target
        .to_str()
        .ok_or_else(|| StoreError::PathNotUtf8(target.to_owned()))?;
    // `VACUUM INTO` accepts an empty file and keeps its mode.
    create_private(target)?;
    if let Err(error) = conn.execute("VACUUM INTO ?1", [path]) {
        std::fs::remove_file(target)?;
        return Err(error.into());
    }
    Ok(())
}

fn require_file(path: &Path) -> Result<(), StoreError> {
    if path.is_file() {
        Ok(())
    } else {
        Err(StoreError::FileNotFound(path.to_owned()))
    }
}
