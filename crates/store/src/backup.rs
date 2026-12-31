//! Backup and restore of the database files. A copy is always taken with `VACUUM INTO`, which
//! reads one consistent snapshot, including what is still only in the WAL.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;
use rusqlite::{Connection, ErrorCode, OpenFlags};

use crate::private_file::create_private;
use crate::{
    BusinessDb, MIGRATIONS, Migrations, StoreError, book, connect, legacy, migrate, read_version,
};

/// The two kinds of database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Registry,
    Book,
}

impl FileKind {
    /// What a file restored under this name will be opened as, if its name says.
    fn of_target(target: &Path) -> Option<Self> {
        let name = target.file_name()?.to_str()?;
        if name == "auden.db" {
            Some(Self::Registry)
        } else if name.ends_with(".auden.db") {
            Some(Self::Book)
        } else {
            None
        }
    }

    fn migrations(self) -> Migrations {
        match self {
            Self::Registry => MIGRATIONS,
            Self::Book => book::MIGRATIONS,
        }
    }
}

/// The files written by one backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub registry: PathBuf,
    pub book: PathBuf,
}

/// Copies the registry at `registry` and the book of `number` into a new directory under `into`,
/// named after the local date and time and the business. The source is only read: it is not
/// migrated, and a program that is writing to it does not stop the backup.
pub fn create_backup(
    registry: &Path,
    number: &BusinessNumber,
    into: &Path,
) -> Result<Backup, StoreError> {
    let registry = legacy::registry_path(registry);
    require_file(&registry)?;
    let db = BusinessDb {
        conn: open_source(&registry)?,
        path: registry,
    };
    refuse_newer(db.connection(), MIGRATIONS)?;
    let book_path = db.book_path(number)?;
    require_file(&book_path)?;
    let book = open_source(&book_path)?;
    refuse_newer(&book, book::MIGRATIONS)?;

    let stamp: String = db.connection().query_row(
        "SELECT strftime('%Y-%m-%d_%H%M%S', 'now', 'localtime')",
        [],
        |row| row.get(0),
    )?;
    std::fs::create_dir_all(into)?;
    // Two businesses may be backed up within the same second.
    let dir = into.join(format!("{stamp}_{number}"));
    // Fails on an existing directory, so an earlier backup is never written over.
    std::fs::create_dir(&dir)?;
    // The layout matches the live one, so the backup directory can be opened as it is.
    std::fs::create_dir(dir.join("books"))?;
    let backup = Backup {
        registry: dir.join("auden.db"),
        book: dir.join("books").join(format!("{number}.auden.db")),
    };
    snapshot(db.connection(), &backup.registry)?;
    snapshot(&book, &backup.book)?;
    Ok(backup)
}

/// Restores a registry or book backup to `target`, which must not exist yet. The backup is
/// refused if it is damaged, was written by a newer schema, does not have exactly the schema of
/// its version, or is not the kind of file the name of `target` calls for.
pub fn restore_backup(file: &Path, target: &Path) -> Result<(), StoreError> {
    restore(file, target, FileKind::of_target(target))
}

pub(crate) fn restore(
    file: &Path,
    target: &Path,
    expected: Option<FileKind>,
) -> Result<(), StoreError> {
    require_file(file)?;
    // A leftover journal next to the target would be replayed into the restored database.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = target.as_os_str().to_owned();
        path.push(suffix);
        if Path::new(&path).exists() {
            return Err(StoreError::TargetExists(path.into()));
        }
    }
    let source = open_checked(file, expected)?;
    snapshot(&source, target)
}

/// Opens `file` for reading once it has passed every check of an incoming database.
pub(crate) fn open_checked(
    file: &Path,
    expected: Option<FileKind>,
) -> Result<Connection, StoreError> {
    require_file(file)?;
    let conn = open_source(file)?;
    check(&conn, file, expected)?;
    Ok(conn)
}

/// Opens a file that is only going to be read. A WAL database needs its index file, which
/// cannot be created in a read-only folder. Without a `-wal` file the database is complete on
/// its own, so it is then read as immutable.
fn open_source(file: &Path) -> Result<Connection, StoreError> {
    let conn = connect(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let probe = conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()));
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    let unopenable = probe.is_err_and(|error| {
        matches!(
            error.sqlite_error_code(),
            Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly)
        )
    });
    if !unopenable || Path::new(&wal).exists() {
        // Any other failure is reported by the caller's own first query.
        return Ok(conn);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    Ok(connect(Path::new(&immutable_uri(file)?), flags)?)
}

fn immutable_uri(file: &Path) -> Result<String, StoreError> {
    let absolute = std::path::absolute(file)?;
    let mut path = absolute
        .to_str()
        .ok_or_else(|| StoreError::PathNotUtf8(file.to_owned()))?
        .to_owned();
    if cfg!(windows) {
        path = path.replace('\\', "/");
    }
    let mut uri = String::from("file://");
    if !path.starts_with('/') {
        uri.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._:".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?immutable=1");
    Ok(uri)
}

fn refuse_newer(conn: &Connection, migrations: Migrations) -> Result<(), StoreError> {
    let found = read_version(conn)?;
    let supported = migrations.last().map_or(0, |&(version, _)| version);
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    Ok(())
}

fn check(conn: &Connection, file: &Path, expected: Option<FileKind>) -> Result<(), StoreError> {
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
    let kind = if is_registry {
        FileKind::Registry
    } else {
        FileKind::Book
    };
    if expected.is_some_and(|expected| expected != kind) {
        return Err(match kind {
            FileKind::Registry => StoreError::RegistryAsBook(file.to_owned()),
            FileKind::Book => StoreError::BookAsRegistry(file.to_owned()),
        });
    }
    let migrations = kind.migrations();
    let supported = migrations.last().map_or(0, |&(version, _)| version);
    if found == 0 {
        return Err(StoreError::NotABackup(file.to_owned()));
    }
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    check_schema(conn, file, migrations, found)
}

/// Compares the tables, triggers and views of `conn` with what the migrations up to `version`
/// produce, so that a file cannot drop the append-only triggers or bring triggers of its own.
fn check_schema(
    conn: &Connection,
    file: &Path,
    migrations: Migrations,
    version: u32,
) -> Result<(), StoreError> {
    let mut reference = Connection::open_in_memory()?;
    let steps = migrations.partition_point(|&(step, _)| step <= version);
    migrate(&mut reference, &migrations[..steps])?;
    let expected = schema(&reference)?;
    let found = schema(conn)?;

    let differs = |difference: &str, (kind, name): &(String, String)| {
        let kind = match kind.as_str() {
            "table" => "טבלה",
            "trigger" => "טריגר",
            _ => "תצוגה",
        };
        Err(StoreError::SchemaMismatch {
            file: file.to_owned(),
            difference: format!("{difference}: {kind} {name}"),
        })
    };
    for (object, sql) in &expected {
        match found.get(object) {
            None => return differs("חסר רכיב", object),
            Some(other) if other != sql => return differs("רכיב ששונה", object),
            Some(_) => {}
        }
    }
    match found.keys().find(|object| !expected.contains_key(object)) {
        Some(object) => differs("רכיב לא מוכר", object),
        None => Ok(()),
    }
}

/// The definition of every table, trigger and view, by type and name.
fn schema(conn: &Connection) -> Result<BTreeMap<(String, String), String>, StoreError> {
    let mut statement = conn.prepare(
        "SELECT type, name, tbl_name || char(10) || COALESCE(sql, '') FROM sqlite_master
         WHERE type IN ('table', 'trigger', 'view') AND name NOT LIKE 'sqlite!_%' ESCAPE '!'",
    )?;
    let rows = statement.query_map([], |row| {
        let sql: String = row.get(2)?;
        // A build from a checkout with Windows line endings stores them in the schema.
        Ok(((row.get(0)?, row.get(1)?), sql.replace("\r\n", "\n")))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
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
