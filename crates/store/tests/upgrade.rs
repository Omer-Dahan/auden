use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_store::{BackupContents, BusinessDb, StoreError, restore_business, verify_backup};
use rusqlite::Connection;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";

fn number() -> BusinessNumber {
    BUSINESS.parse().unwrap()
}

fn registry_with_one_business() -> (TempDir, BusinessDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "סטודיו".to_owned(),
        number: number(),
        kind: BusinessType::Exempt,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Exempt.default_vat_status(),
    })
    .unwrap();
    (dir, db)
}

/// A file as an older program left it: the first `version` migrations of `chain`.
fn old_file(path: &Path, chain: &str, version: usize) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(chain);
    let mut steps: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .collect();
    steps.sort();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY)")
        .unwrap();
    for (number, step) in (1..).zip(steps.iter().take(version)) {
        conn.execute_batch(&std::fs::read_to_string(step).unwrap())
            .unwrap();
        conn.execute("INSERT INTO schema_version VALUES (?1)", [number])
            .unwrap();
    }
}

fn version_of(path: &Path) -> u32 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT MAX(version) FROM schema_version", [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn backups(dir: &TempDir) -> Vec<PathBuf> {
    match std::fs::read_dir(dir.path().join("backups")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn book_file(dir: &TempDir) -> PathBuf {
    dir.path()
        .join("books")
        .join(format!("{BUSINESS}.auden.db"))
}

#[test]
fn an_old_book_is_backed_up_before_its_upgrade() {
    let (dir, db) = registry_with_one_business();
    old_file(&book_file(&dir), "migrations/book", 50);

    let book = db.open_book(&number()).unwrap();
    assert!(book.schema_version().unwrap() > 50);
    drop(db.open_book(&number()).unwrap());

    let found = backups(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(version_of(&found[0]), 50);
    assert!(matches!(
        verify_backup(&found[0]).unwrap(),
        BackupContents::Business(business) if business.number == number()
    ));
    let other = tempfile::tempdir().unwrap();
    let restored = restore_business(&found[0], &other.path().join("auden.db"), None, None).unwrap();
    assert_eq!(version_of(&restored.book), 50);

    let logged: String = db
        .connection()
        .query_row("SELECT file FROM backup_log", [], |row| row.get(0))
        .unwrap();
    assert_eq!(Path::new(&logged), found[0]);
}

#[test]
fn a_blocked_folder_leaves_the_book_at_its_version() {
    let (dir, db) = registry_with_one_business();
    old_file(&book_file(&dir), "migrations/book", 50);
    std::fs::write(dir.path().join("backups"), "").unwrap();

    let error = db.open_book(&number()).unwrap_err();
    assert!(matches!(
        error,
        StoreError::UpgradeBackup { version: 50, .. }
    ));
    assert!(
        error
            .to_string()
            .starts_with("השדרוג לא בוצע כי הגיבוי שלפניו נכשל, והקובץ נשאר בגרסה 50.")
    );
    assert_eq!(version_of(&book_file(&dir)), 50);
    let failures: u32 = db
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM backup_log WHERE error IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failures, 1);
}

#[test]
fn new_files_are_not_backed_up() {
    let (dir, db) = registry_with_one_business();
    db.open_book(&number()).unwrap();
    assert!(backups(&dir).is_empty());
}

#[test]
fn an_old_registry_is_backed_up_before_its_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let registry = dir.path().join("auden.db");
    old_file(&registry, "migrations", 2);

    let db = BusinessDb::open(&registry).unwrap();
    assert_eq!(db.schema_version().unwrap(), 5);
    let found = backups(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(version_of(&found[0]), 2);
}
