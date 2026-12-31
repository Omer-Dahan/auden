//! Backup and restore. A backup is one file per business: a copy of its book, plus its own line
//! of the registry. A copy is always taken with `VACUUM INTO`, which reads one consistent
//! snapshot, including what is still only in the WAL. Older backups are folders holding the
//! whole registry and a book, and are still read.
//!
//! A backup restored over an existing business replaces the content of its book inside one
//! transaction. The file stays, so a program that has it open reads the new content.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber};
use rusqlite::{Connection, ErrorCode, OpenFlags, params};

use crate::private_file::create_private;
use crate::{
    BusinessDb, MIGRATIONS, Migrations, StoreError, book, business, connect, create_data_dirs,
    legacy, migrate, read_version, upgrade,
};

pub(crate) const EXTENSION: &str = "auden-backup";

/// The table that makes a book copy a backup file: the registry line of its business.
const BUSINESS_TABLE: &str = "CREATE TABLE backup_business (name TEXT NOT NULL, \
     number TEXT NOT NULL, type TEXT NOT NULL, address TEXT NOT NULL, phone TEXT NOT NULL, \
     email TEXT NOT NULL, start_year INTEGER, active INTEGER NOT NULL, vat_status TEXT NOT NULL)";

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

/// What a backup holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupContents {
    /// One backup file, and the business it belongs to.
    Business(Box<Business>),
    /// A folder of the old form, and the numbers of the businesses whose books are in it.
    Folder(Vec<String>),
}

/// A backup found in a directory. `contents` is the reason when it cannot be restored.
#[derive(Debug)]
pub struct ListedBackup {
    pub path: PathBuf,
    pub contents: Result<BackupContents, StoreError>,
}

/// A business restored from a backup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// The number the backup was taken under.
    pub backed_up: BusinessNumber,
    /// The number it was restored under.
    pub number: BusinessNumber,
    pub book: PathBuf,
}

/// Writes the business `number` of the registry at `registry` into one new file in `into`, named
/// after the local date and time and the business. The source is only read: it is not migrated,
/// and a program that is writing to it does not stop the backup.
pub fn create_backup(
    registry: &Path,
    number: &BusinessNumber,
    into: &Path,
) -> Result<PathBuf, StoreError> {
    write_backup(registry, number, into, "")
}

/// [`create_backup`] with `suffix` after the business number, which says why it was taken.
pub(crate) fn write_backup(
    registry: &Path,
    number: &BusinessNumber,
    into: &Path,
    suffix: &str,
) -> Result<PathBuf, StoreError> {
    let registry = legacy::registry_path(registry);
    require_file(&registry)?;
    let db = BusinessDb {
        conn: open_source(&registry)?,
        path: registry,
    };
    refuse_newer(db.connection(), MIGRATIONS)?;
    let business = db.find_business(number)?;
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
    // Two businesses may be backed up within the same second, and one business twice.
    let stem = format!("{stamp}_{number}{suffix}");
    let mut target = into.join(format!("{stem}.{EXTENSION}"));
    let mut attempt = 1;
    while target.exists() {
        attempt += 1;
        target = into.join(format!("{stem}-{attempt}.{EXTENSION}"));
    }
    write_new(&target, |partial| {
        snapshot(&book, partial)?;
        add_business_line(partial, &business)
    })?;
    Ok(target)
}

/// Builds `target`, which must not exist, under another name, so that a failure leaves no file
/// and an unfinished one is never taken for complete.
pub(crate) fn write_new(
    target: &Path,
    build: impl FnOnce(&Path) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    refuse_existing(target)?;
    let mut partial = target.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    refuse_existing(&partial)?;
    let written = build(&partial).and_then(|()| Ok(std::fs::rename(&partial, target)?));
    if written.is_err() {
        // The first error is the one to report.
        let _ = std::fs::remove_file(&partial);
    }
    written
}

pub(crate) fn add_business_line(file: &Path, business: &Business) -> Result<(), StoreError> {
    let conn = connect(file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // A backup is a single file, with no journal of its own beside it.
    conn.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;
    conn.execute_batch(&format!("BEGIN; {BUSINESS_TABLE}"))?;
    conn.execute(
        "INSERT INTO backup_business VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            business.name,
            business.number.as_str(),
            business.kind.code(),
            business.address,
            business.phone,
            business.email,
            business.start_year,
            business.active,
            business.vat_status.code(),
        ],
    )?;
    conn.execute_batch("COMMIT")?;
    Ok(())
}

/// Whether `file` reads as a one-business backup. A damaged one may not, so its name counts too.
pub fn is_backup_file(file: &Path) -> bool {
    file.extension().is_some_and(|found| found == EXTENSION)
        || file.is_file()
            && open_source(file).is_ok_and(|conn| has_table(&conn, "backup_business") == Ok(true))
}

/// Opens a backup file that has passed every check, with the business it belongs to.
fn open_backup(file: &Path) -> Result<(Connection, Business), StoreError> {
    require_file(file)?;
    let conn = open_source(file)?;
    check_integrity(&conn, file)?;
    // SQLite reads a last page that was cut short as if it ended in zeros.
    let page: u32 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    if file.metadata()?.len() % u64::from(page) != 0 {
        return Err(StoreError::BackupCorrupt(file.to_owned()));
    }
    let not_a_backup = || StoreError::NotABackup(file.to_owned());
    if !has_table(&conn, "backup_business")? {
        return Err(not_a_backup());
    }
    let version = checked_version(&conn, file, book::MIGRATIONS)?;
    check_schema(&conn, file, book::MIGRATIONS, version, Some(BUSINESS_TABLE))?;
    let business = conn
        .query_row("SELECT * FROM backup_business", [], business::from_row)
        .map_err(|_| not_a_backup())?;
    Ok((conn, business))
}

/// Checks a backup file, a folder of the old form, or one database file of such a folder.
pub fn verify_backup(path: &Path) -> Result<BackupContents, StoreError> {
    if path.is_dir() {
        return verify_folder(path);
    }
    if is_backup_file(path) {
        let (_, business) = open_backup(path)?;
        return Ok(BackupContents::Business(Box::new(business)));
    }
    open_checked(path, FileKind::of_target(path))?;
    Ok(BackupContents::Folder(Vec::new()))
}

fn verify_folder(dir: &Path) -> Result<BackupContents, StoreError> {
    let registry = legacy::registry_path(&dir.join("auden.db"));
    open_checked(&registry, Some(FileKind::Registry))?;
    let mut numbers = Vec::new();
    for entry in std::fs::read_dir(dir.join("books"))? {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let Some((number, "db")) = name.and_then(|name| name.rsplit_once('.')) else {
            continue;
        };
        open_checked(&path, Some(FileKind::Book))?;
        numbers.extend(number.split('.').next().map(str::to_owned));
    }
    if numbers.is_empty() {
        return Err(StoreError::NotABackup(dir.to_owned()));
    }
    numbers.sort();
    Ok(BackupContents::Folder(numbers))
}

/// The backups directly inside `dir`, by name, which starts with the time they were taken.
pub fn list_backups(dir: &Path) -> Result<Vec<ListedBackup>, StoreError> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let is_folder = path.is_dir() && legacy::registry_path(&path.join("auden.db")).is_file();
        if is_folder || path.is_file() && path.extension().is_some_and(|e| e == EXTENSION) {
            let contents = verify_backup(&path);
            found.push(ListedBackup { path, contents });
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Restores a backup file into the registry at `registry`, which is created if missing, and
/// writes the book next to it. A registry line already there is kept, and an existing book is
/// never written over. A file of another business than `expected` is refused. `as_number`
/// restores under another number than the one backed up.
pub fn restore_business(
    file: &Path,
    registry: &Path,
    expected: Option<&BusinessNumber>,
    as_number: Option<&BusinessNumber>,
) -> Result<Restored, StoreError> {
    // Checked before the registry is opened, so that a refused file leaves nothing behind.
    let (source, mut business) = open_backup(file)?;
    let backed_up = business.number.clone();
    if let Some(expected) = expected
        && *expected != backed_up
    {
        return Err(StoreError::WrongBusiness {
            found: backed_up,
            expected: expected.clone(),
        });
    }
    if let Some(number) = as_number {
        business.number = number.clone();
    }
    let number = business.number.clone();

    let db = BusinessDb::open(registry)?;
    let known = match db.find_business(&number) {
        Ok(_) => true,
        Err(StoreError::BusinessNotFound(_)) => false,
        Err(err) => return Err(err),
    };
    let books = db.path.parent().unwrap_or(&db.path).join("books");
    let target = if known {
        db.book_path(&number)?
    } else {
        books.join(format!("{number}.auden.db"))
    };
    create_data_dirs(&books)?;
    refuse_leftovers(&target)?;
    write_new(&target, |partial| {
        snapshot(&source, partial)?;
        let conn = connect(partial, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.execute_batch("DROP TABLE backup_business")?;
        Ok(())
    })?;
    if !known && let Err(err) = db.add_business(&business) {
        std::fs::remove_file(&target)?;
        return Err(err);
    }
    Ok(Restored {
        backed_up,
        number,
        book: target,
    })
}

/// What [`replace_book`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub book: PathBuf,
    /// The backup of the book as it was just before.
    pub safety: PathBuf,
}

/// Replaces the content of the book of the registered business `number` with a backup file of
/// that business. Numbering never goes back: every series continues from the higher of the two.
/// A safety backup of the book is written first. On failure the book is left as it was.
pub fn replace_book(
    file: &Path,
    registry: &Path,
    number: &BusinessNumber,
) -> Result<Replaced, StoreError> {
    let (source, business) = open_backup(file)?;
    if business.number != *number {
        return Err(StoreError::WrongBusiness {
            found: business.number,
            expected: number.clone(),
        });
    }
    let db = BusinessDb::open(registry)?;
    let book = db.open_book(number)?;
    let path = db.book_path(number)?;

    // The backup is brought to the current schema in a copy of its own.
    let mut staged = path.as_os_str().to_owned();
    staged.push(".restore");
    let staged = PathBuf::from(staged);
    refuse_leftovers(&staged)?;
    let replaced = stage(&source, &staged).and_then(|()| {
        let conn = book.connection();
        // Rows are removed and added table by table; the keys are checked before the commit.
        conn.pragma_update(None, "foreign_keys", false)?;
        let staged = staged
            .to_str()
            .ok_or_else(|| StoreError::PathNotUtf8(staged.clone()))?;
        conn.execute("ATTACH DATABASE ?1 AS restored", [staged])?;
        // Taken before the safety backup, so that nothing is written between it and the swap.
        let tx = book.write()?;
        let safety = write_backup(
            &db.path,
            number,
            &upgrade::backups_dir(&db.path),
            "_restore",
        )?;
        replace_content(&tx)?;
        if tx.prepare("PRAGMA main.foreign_key_check")?.exists([])? {
            return Err(StoreError::BackupCorrupt(file.to_owned()));
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        book.audit(&tx, "backup-restore", &name)?;
        tx.commit()?;
        Ok(safety)
    });
    // Detaches the copy before it is removed.
    drop(book);
    // It is only a copy, and the outcome of the restore is the one to report.
    let _ = std::fs::remove_file(&staged);
    Ok(Replaced {
        safety: replaced?,
        book: path,
    })
}

fn stage(source: &Connection, staged: &Path) -> Result<(), StoreError> {
    snapshot(source, staged)?;
    let mut conn = connect(staged, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute_batch("DROP TABLE backup_business")?;
    migrate(&mut conn, book::MIGRATIONS, |_| Ok(()))
}

/// Makes every table of `main` hold the rows of the attached `restored`, except that the number
/// series never go back. The triggers guard issued records and closed periods against edits,
/// which this is not, so they are lifted for the length of the caller's transaction.
fn replace_content(conn: &Connection) -> Result<(), StoreError> {
    let names = |sql: &str| -> rusqlite::Result<Vec<(String, String)>> {
        conn.prepare(sql)?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    };
    let triggers = names("SELECT name, sql FROM main.sqlite_master WHERE type = 'trigger'")?;
    let tables = names(
        "SELECT name, sql FROM main.sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite!_%' ESCAPE '!'",
    )?;
    conn.execute_batch(
        "CREATE TEMP TABLE issued AS SELECT kind, last FROM main.document_counter;
         CREATE TEMP TABLE issued_cheques AS SELECT * FROM main.cheque_series;",
    )?;
    for (name, _) in &triggers {
        conn.execute_batch(&format!("DROP TRIGGER main.\"{name}\""))?;
    }
    for (table, _) in &tables {
        conn.execute_batch(&format!(
            "DELETE FROM main.\"{table}\";
             INSERT INTO main.\"{table}\" SELECT * FROM restored.\"{table}\";"
        ))?;
    }
    conn.execute_batch(
        "INSERT INTO main.document_counter (kind, last)
             SELECT kind, last FROM temp.issued WHERE true
             ON CONFLICT (kind) DO UPDATE SET last = MAX(last, excluded.last);
         UPDATE main.cheque_series AS series SET next_cheque = MAX(next_cheque, COALESCE(
             (SELECT next_cheque FROM temp.issued_cheques AS old WHERE old.bank = series.bank
              AND old.branch = series.branch AND old.number = series.number), 0));
         DROP TABLE temp.issued;
         DROP TABLE temp.issued_cheques;",
    )?;
    for (_, sql) in &triggers {
        conn.execute_batch(sql)?;
    }
    Ok(())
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
    refuse_leftovers(target)?;
    let source = open_checked(file, expected)?;
    snapshot(&source, target)
}

fn refuse_existing(path: &Path) -> Result<(), StoreError> {
    if path.exists() {
        return Err(StoreError::TargetExists(path.to_owned()));
    }
    Ok(())
}

/// A leftover journal next to a target would be replayed into the restored database.
fn refuse_leftovers(target: &Path) -> Result<(), StoreError> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = target.as_os_str().to_owned();
        path.push(suffix);
        refuse_existing(Path::new(&path))?;
    }
    Ok(())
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
pub(crate) fn open_source(file: &Path) -> Result<Connection, StoreError> {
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

pub(crate) fn check_integrity(conn: &Connection, file: &Path) -> Result<(), StoreError> {
    let corrupt = || StoreError::BackupCorrupt(file.to_owned());
    let verdict: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|_| corrupt())?;
    if verdict != "ok" {
        return Err(corrupt());
    }
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )
}

/// The schema version of `conn`, if it is one that `migrations` can produce.
fn checked_version(
    conn: &Connection,
    file: &Path,
    migrations: Migrations,
) -> Result<u32, StoreError> {
    let found = read_version(conn).map_err(|_| StoreError::NotABackup(file.to_owned()))?;
    if found == 0 {
        return Err(StoreError::NotABackup(file.to_owned()));
    }
    let supported = migrations.last().map_or(0, |&(version, _)| version);
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    Ok(found)
}

fn check(conn: &Connection, file: &Path, expected: Option<FileKind>) -> Result<(), StoreError> {
    check_integrity(conn, file)?;
    // Only the registry has a list of businesses; each kind has a migration chain of its own.
    let kind = if has_table(conn, "business")? {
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
    let version = checked_version(conn, file, migrations)?;
    check_schema(conn, file, migrations, version, None)
}

/// Compares the tables, triggers and views of `conn` with what the migrations up to `version`
/// produce, plus `extra`, so that a file cannot drop the append-only triggers or bring triggers of its own.
fn check_schema(
    conn: &Connection,
    file: &Path,
    migrations: Migrations,
    version: u32,
    extra: Option<&str>,
) -> Result<(), StoreError> {
    let mut reference = Connection::open_in_memory()?;
    let steps = migrations.partition_point(|&(step, _)| step <= version);
    migrate(&mut reference, &migrations[..steps], |_| Ok(()))?;
    if let Some(extra) = extra {
        reference.execute_batch(extra)?;
    }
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

pub(crate) fn snapshot(conn: &Connection, target: &Path) -> Result<(), StoreError> {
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
