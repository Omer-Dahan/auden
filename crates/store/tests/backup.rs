use std::path::Path;

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::report::Period;
use auden_store::{Backup, BookDb, BusinessDb, StoreError, create_backup, restore_backup};
use chrono::NaiveDate;
use rusqlite::Connection;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";

fn customer(name: &str) -> Customer {
    Customer {
        name: name.to_owned(),
        kind: CardKind::Customer,
        tax_id: None,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

/// A registry with one business whose book holds many cards. Both handles stay open, so the
/// latest rows are still in the WAL when a backup is taken.
fn live() -> (TempDir, BusinessDb, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    db.add_business(&Business {
        name: "סטודיו".to_owned(),
        number: number.clone(),
        kind: BusinessType::Exempt,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Exempt.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for index in 0..300 {
        book.add_customer(&customer(&format!("לקוח {index}")))
            .unwrap();
    }
    (dir, db, book)
}

fn backup(dir: &TempDir) -> Backup {
    create_backup(
        &dir.path().join("auden.db"),
        &BUSINESS.parse().unwrap(),
        &dir.path().join("backups"),
    )
    .unwrap()
}

fn row_counts(path: &Path) -> Vec<(String, i64)> {
    let conn = Connection::open(path).unwrap();
    let mut statement = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let sql = format!("SELECT COUNT(*) FROM \"{name}\"");
            let count = conn.query_row(&sql, [], |row| row.get(0)).unwrap();
            (name, count)
        })
        .collect()
}

#[test]
fn restored_backup_has_identical_row_counts() {
    let (dir, db, book) = live();
    let backup = backup(&dir);
    let restored_registry = dir.path().join("restored.db");
    let restored_book = dir.path().join("restored-book.db");
    restore_backup(&backup.registry, &restored_registry).unwrap();
    restore_backup(&backup.book, &restored_book).unwrap();

    let source_book = db.book_path(&BUSINESS.parse().unwrap()).unwrap();
    assert_eq!(
        row_counts(&restored_registry),
        row_counts(&dir.path().join("auden.db"))
    );
    assert_eq!(row_counts(&restored_book), row_counts(&source_book));
    assert!(row_counts(&restored_book).contains(&("customer".to_owned(), 300)));
    drop(book);
}

#[test]
fn corrupted_file_is_refused() {
    let (dir, _db, _book) = live();
    let backup = backup(&dir);
    let target = dir.path().join("restored.db");

    let mut bytes = std::fs::read(&backup.book).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle - 4096..middle + 4096].fill(0xA5);
    std::fs::write(&backup.book, bytes).unwrap();
    assert!(matches!(
        restore_backup(&backup.book, &target),
        Err(StoreError::BackupCorrupt(_))
    ));

    std::fs::write(&backup.registry, "not a database").unwrap();
    assert!(matches!(
        restore_backup(&backup.registry, &target),
        Err(StoreError::BackupCorrupt(_))
    ));
    assert!(!target.exists());
}

#[test]
fn newer_schema_and_existing_target_are_refused() {
    let (dir, _db, _book) = live();
    let backup = backup(&dir);

    assert!(matches!(
        restore_backup(&backup.book, &backup.registry),
        Err(StoreError::TargetExists(_))
    ));

    Connection::open(&backup.book)
        .unwrap()
        .execute("INSERT INTO schema_version (version) VALUES (999)", [])
        .unwrap();
    assert!(matches!(
        restore_backup(&backup.book, &dir.path().join("restored.db")),
        Err(StoreError::SchemaTooNew { found: 999, .. })
    ));
}

#[test]
fn csv_starts_with_bom_and_hebrew_header() {
    let (_dir, _db, book) = live();
    book.add_customer(&customer("=1+1, בע\"מ")).unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
    let period = Period::new(day, day).unwrap();

    let customers = book.customers_csv().unwrap();
    assert!(customers.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(customers.starts_with("\u{feff}מספר כרטיס,שם,סוג,"));
    assert!(customers.contains("\"'=1+1, בע\"\"מ\""));
    assert!(
        book.trial_balance_csv(period)
            .unwrap()
            .starts_with("\u{feff}חשבון,שם החשבון,חובה,זכות,")
    );
    assert!(matches!(
        book.ledger_csv(1, period),
        Err(StoreError::AccountNotFound(1))
    ));
}

#[test]
fn tampered_schema_is_refused() {
    let (dir, _db, _book) = live();
    let backup = backup(&dir);
    let target = dir.path().join("restored.db");

    let cases = [
        "DROP TRIGGER issued_document_update",
        "CREATE TRIGGER planted AFTER INSERT ON customer BEGIN DELETE FROM customer; END",
        "CREATE VIEW planted AS SELECT 1",
        "ALTER TABLE customer ADD COLUMN planted TEXT",
    ];
    for (index, sql) in cases.iter().enumerate() {
        let tampered = dir.path().join(format!("tampered-{index}.db"));
        std::fs::copy(&backup.book, &tampered).unwrap();
        Connection::open(&tampered)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        assert!(
            matches!(
                restore_backup(&tampered, &target),
                Err(StoreError::SchemaMismatch { .. })
            ),
            "{sql}"
        );
    }
    assert!(!target.exists());
}

#[test]
fn registry_and_book_are_not_interchangeable() {
    let (dir, db, book) = live();
    let backup = backup(&dir);
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    let restored_book = dir.path().join("restored-book.db");
    restore_backup(&backup.book, &restored_book).unwrap();

    assert!(matches!(
        restore_backup(&backup.registry, &dir.path().join("1.auden.db")),
        Err(StoreError::RegistryAsBook(_))
    ));
    std::fs::create_dir(dir.path().join("other")).unwrap();
    assert!(matches!(
        restore_backup(&backup.book, &dir.path().join("other/auden.db")),
        Err(StoreError::BookAsRegistry(_))
    ));

    // An import directory whose book is really the registry, and then the reverse.
    drop(book);
    let source = backup.registry.parent().unwrap();
    std::fs::copy(&backup.registry, &backup.book).unwrap();
    std::fs::remove_file(db.book_path(&number).unwrap()).unwrap();
    assert!(matches!(
        db.import_business(source, &number),
        Err(StoreError::RegistryAsBook(_))
    ));
    assert!(!db.book_path(&number).unwrap().exists());

    let swapped = dir.path().join("swapped");
    std::fs::create_dir(&swapped).unwrap();
    std::fs::copy(&restored_book, swapped.join("auden.db")).unwrap();
    assert!(matches!(
        db.import_business(&swapped, &number),
        Err(StoreError::BookAsRegistry(_))
    ));
}
