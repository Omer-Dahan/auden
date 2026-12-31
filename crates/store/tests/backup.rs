use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::report::Period;
use auden_store::{
    BackupContents, BookDb, BusinessDb, StoreError, create_backup, list_backups, replace_book,
    restore_backup, restore_business, verify_backup,
};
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

/// A backup of the old form: a folder with the whole registry and one book.
struct Folder {
    registry: PathBuf,
    book: PathBuf,
}

fn backup(dir: &TempDir) -> Folder {
    let root = dir.path().join("old");
    std::fs::create_dir_all(root.join("books")).unwrap();
    let folder = Folder {
        registry: root.join("auden.db"),
        book: root.join("books").join(format!("{BUSINESS}.auden.db")),
    };
    let live_book = dir
        .path()
        .join("books")
        .join(format!("{BUSINESS}.auden.db"));
    for (source, target) in [
        (dir.path().join("auden.db"), &folder.registry),
        (live_book, &folder.book),
    ] {
        Connection::open(source)
            .unwrap()
            .execute("VACUUM INTO ?1", [target.to_str().unwrap()])
            .unwrap();
    }
    folder
}

fn backup_file(dir: &TempDir, number: &str) -> PathBuf {
    create_backup(
        &dir.path().join("auden.db"),
        &number.parse().unwrap(),
        &dir.path().join("backups"),
    )
    .unwrap()
}

/// Adds another business, with a book of one card.
fn add(db: &BusinessDb, number: &str, name: &str) {
    let mut business = db.find_business(&BUSINESS.parse().unwrap()).unwrap();
    business.number = number.parse().unwrap();
    business.name = name.to_owned();
    db.add_business(&business).unwrap();
    db.open_book(&business.number)
        .unwrap()
        .add_customer(&customer("כרטיס"))
        .unwrap();
}

fn contains(file: &Path, text: &str) -> bool {
    std::fs::read(file)
        .unwrap()
        .windows(text.len())
        .any(|window| window == text.as_bytes())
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

fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push((path.clone(), std::fs::read(path).unwrap()));
        }
    }
    found.sort();
    found
}

fn version(path: &Path) -> u32 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT MAX(version) FROM schema_version", [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// Replaces the book with an empty one that stopped at schema version 50.
fn downgrade_book(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE schema_version (version INTEGER PRIMARY KEY)",
    )
    .unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations/book");
    let mut steps: Vec<_> = std::fs::read_dir(migrations)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    steps.sort();
    for (version, step) in (1u32..=50).zip(steps) {
        conn.execute_batch(&std::fs::read_to_string(step).unwrap())
            .unwrap();
        conn.execute("INSERT INTO schema_version VALUES (?1)", [version])
            .unwrap();
    }
}

#[test]
fn backup_does_not_migrate_the_source() {
    let (dir, db, book) = live();
    let source = db.book_path(&BUSINESS.parse().unwrap()).unwrap();
    drop(book);
    downgrade_book(&source);

    let file = backup_file(&dir, BUSINESS);

    assert_eq!(version(&source), 50);
    assert_eq!(version(&file), 50);
    verify_backup(&file).unwrap();
}

#[test]
fn backup_succeeds_while_the_source_is_locked_for_writing() {
    let (dir, db, book) = live();
    for conn in [db.connection(), book.connection()] {
        conn.execute_batch("BEGIN IMMEDIATE; CREATE TABLE uncommitted (id INTEGER)")
            .unwrap();
    }

    let file = backup_file(&dir, BUSINESS);

    assert!(row_counts(&file).contains(&("customer".to_owned(), 300)));
}

#[cfg(unix)]
#[test]
fn import_from_a_read_only_folder_leaves_it_untouched() {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    let (dir, _db, _book) = live();
    let backup = backup(&dir);
    let source = backup.registry.parent().unwrap();
    // As copied from a live installation, where both files are in WAL mode.
    for file in [&backup.registry, &backup.book] {
        Connection::open(file)
            .unwrap()
            .execute_batch("PRAGMA journal_mode = WAL")
            .unwrap();
    }
    let before = files(source);
    let folders = [source.join("books"), source.to_owned()];
    let set_mode = |mode| {
        for folder in &folders {
            std::fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
        }
    };
    set_mode(0o500);

    let other = tempfile::tempdir().unwrap();
    let target = BusinessDb::open(other.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    let imported = target.import_business(source, &number);
    let after = files(source);
    set_mode(0o700);

    imported.unwrap();
    assert_eq!(after, before);
    assert!(
        row_counts(&target.book_path(&number).unwrap()).contains(&("customer".to_owned(), 300))
    );
}

const NUMBERS: [(&str, &str); 3] = [
    (BUSINESS, "סטודיו"),
    ("510000003", "מאפיית הגליל"),
    ("520000001", "נגריית השרון"),
];

fn three() -> (TempDir, BusinessDb, Vec<PathBuf>) {
    let (dir, db, _book) = live();
    for (number, name) in &NUMBERS[1..] {
        add(&db, number, name);
    }
    let files = NUMBERS
        .iter()
        .map(|(number, _)| backup_file(&dir, number))
        .collect();
    (dir, db, files)
}

#[test]
fn a_backup_file_never_names_another_business() {
    let (_dir, _db, files) = three();
    for (file, (number, name)) in files.iter().zip(NUMBERS) {
        assert!(contains(file, name));
        for (other_number, other_name) in NUMBERS.iter().filter(|(other, _)| *other != number) {
            assert!(!contains(file, other_name), "{other_name} in {name}");
            assert!(!contains(file, other_number));
        }
    }
}

#[test]
fn an_empty_registry_is_rebuilt_from_the_three_files() {
    let (dir, db, files) = three();
    let other = tempfile::tempdir().unwrap();
    let registry = other.path().join("auden.db");
    for file in &files {
        restore_business(file, &registry, None, None).unwrap();
    }

    let rebuilt = BusinessDb::open(&registry).unwrap();
    assert_eq!(
        rebuilt.list_businesses().unwrap(),
        db.list_businesses().unwrap()
    );
    for (number, _) in NUMBERS {
        let number: BusinessNumber = number.parse().unwrap();
        let book = rebuilt.book_path(&number).unwrap();
        assert_eq!(
            row_counts(&book),
            row_counts(&db.book_path(&number).unwrap())
        );
        rebuilt.open_book(&number).unwrap();
        create_backup(&registry, &number, &dir.path().join("again")).unwrap();
    }
    assert!(matches!(
        restore_business(&files[0], &registry, None, None),
        Err(StoreError::TargetExists(_))
    ));
}

#[test]
fn trimmed_and_wrong_business_files_are_refused() {
    let (dir, _db, files) = three();
    let other = tempfile::tempdir().unwrap();
    let registry = other.path().join("auden.db");

    assert!(matches!(
        restore_business(
            &files[0],
            &registry,
            Some(&"510000003".parse().unwrap()),
            None
        ),
        Err(StoreError::WrongBusiness { .. })
    ));
    let whole = std::fs::read(&files[0]).unwrap();
    let trimmed = dir.path().join("trimmed.auden-backup");
    for length in [whole.len() - 1, whole.len() - 4096, whole.len() / 2, 50] {
        std::fs::write(&trimmed, &whole[..length]).unwrap();
        assert!(
            restore_business(&trimmed, &registry, None, None).is_err(),
            "{length}"
        );
        assert!(verify_backup(&trimmed).is_err(), "{length}");
    }
    assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
}

#[test]
fn another_number_is_reported() {
    let (_dir, _db, _book) = live();
    let file = backup_file(&_dir, BUSINESS);
    let other = tempfile::tempdir().unwrap();
    let registry = other.path().join("auden.db");
    let number: BusinessNumber = "510000003".parse().unwrap();

    let done = restore_business(&file, &registry, None, Some(&number)).unwrap();

    assert_eq!(done.backed_up, BUSINESS.parse().unwrap());
    assert_eq!(done.number, number);
    assert!(done.book.is_file());
}

#[test]
fn a_failed_write_leaves_no_file() {
    let (dir, db, book) = live();
    let source = db.book_path(&BUSINESS.parse().unwrap()).unwrap();
    drop(book);
    let mut bytes = std::fs::read(&source).unwrap();
    let end = bytes.len();
    bytes[end / 2..end].fill(0xA5);
    std::fs::write(&source, bytes).unwrap();
    let into = dir.path().join("backups");

    let result = create_backup(
        &dir.path().join("auden.db"),
        &BUSINESS.parse().unwrap(),
        &into,
    );

    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(into).map_or(0, Iterator::count), 0);
}

#[test]
fn the_old_folder_form_still_reads() {
    let (dir, _db, _book) = live();
    let folder = backup(&dir);
    let root = folder.registry.parent().unwrap();
    let numbers = BackupContents::Folder(vec![BUSINESS.to_owned()]);
    assert_eq!(verify_backup(root).unwrap(), numbers);
    let listed = list_backups(dir.path()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, root);

    let other = tempfile::tempdir().unwrap();
    let target = BusinessDb::open(other.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    target.import_business(root, &number).unwrap();
    assert!(
        row_counts(&target.book_path(&number).unwrap()).contains(&("customer".to_owned(), 300))
    );
}

#[test]
fn two_businesses_backed_up_in_the_same_second_both_get_their_file() {
    let (dir, db, _book) = live();
    add(&db, "510000003", "שני");

    // Retried until both fall within one second of the clock.
    let (first, other) = loop {
        let into = tempfile::tempdir_in(dir.path()).unwrap().keep();
        let run = |number: &str| {
            create_backup(
                &dir.path().join("auden.db"),
                &number.parse().unwrap(),
                &into,
            )
            .unwrap()
        };
        let pair = (run(BUSINESS), run("510000003"));
        let stamp = |file: &Path| file.file_name().unwrap().to_str().unwrap()[..17].to_owned();
        if stamp(&pair.0) == stamp(&pair.1) {
            break pair;
        }
    };

    assert!(first.is_file());
    assert!(other.is_file());
}

fn quote(book: &BookDb) -> u32 {
    book.add_issued(&DocumentContent {
        kind: DocumentKind::Quote,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        due: None,
        customer: 1,
        notes: String::new(),
        lines: vec![DocumentLine {
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: 100,
            item: None,
            sort_code: None,
            project: None,
        }],
    })
    .unwrap()
    .number
    .unwrap()
}

/// A book with one quote, backed up, and then a second quote and one more card.
fn changed_since_backup() -> (TempDir, BusinessDb, BookDb, PathBuf) {
    let (dir, db, book) = live();
    quote(&book);
    let file = backup_file(&dir, BUSINESS);
    quote(&book);
    book.add_customer(&customer("אחרי הגיבוי")).unwrap();
    (dir, db, book, file)
}

fn replace(dir: &TempDir, file: &Path) -> Result<auden_store::Replaced, StoreError> {
    replace_book(
        file,
        &dir.path().join("auden.db"),
        &BUSINESS.parse().unwrap(),
    )
}

#[test]
fn numbering_continues_after_restoring_an_older_quote() {
    let (dir, _db, book, file) = changed_since_backup();

    replace(&dir, &file).unwrap();

    assert_eq!(book.next_number(DocumentKind::Quote).unwrap(), 3);
    assert_eq!(quote(&book), 3);
}

#[test]
fn replacing_writes_a_safety_backup_first() {
    let (dir, _db, _book, file) = changed_since_backup();

    let done = replace(&dir, &file).unwrap();

    assert!(done.safety.starts_with(dir.path().join("backups")));
    assert!(done.safety.to_str().unwrap().contains("_restore"));
    verify_backup(&done.safety).unwrap();
    assert!(row_counts(&done.safety).contains(&("customer".to_owned(), 301)));
}

#[test]
fn a_second_connection_sees_the_replaced_content() {
    let (dir, _db, book, file) = changed_since_backup();
    let count = "SELECT COUNT(*) FROM customer";
    let cards = |book: &BookDb| -> i64 {
        book.connection()
            .query_row(count, [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(cards(&book), 301);

    replace(&dir, &file).unwrap();

    assert_eq!(cards(&book), 300);
    // The guards on issued documents are back.
    assert!(
        book.connection()
            .execute("DELETE FROM document", [])
            .is_err()
    );
}

#[test]
fn a_failure_halfway_leaves_the_book_as_it_was() {
    let (dir, db, _book, file) = changed_since_backup();
    // A line of no entry passes the checks of the file and fails those of the finished book.
    Connection::open(&file)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_line (entry_id, line_no, account, side, amount)
             VALUES (999, 1, 999, 'debit', 1)",
        )
        .unwrap();
    let path = db.book_path(&BUSINESS.parse().unwrap()).unwrap();
    let before = row_counts(&path);

    assert!(matches!(
        replace(&dir, &file),
        Err(StoreError::BackupCorrupt(_))
    ));

    assert_eq!(row_counts(&path), before);
    let mut staged = path.into_os_string();
    staged.push(".restore");
    assert!(!Path::new(&staged).exists());
}

#[test]
fn replacing_is_recorded_in_the_audit_journal() {
    let (dir, _db, book, file) = changed_since_backup();

    replace(&dir, &file).unwrap();

    let log = book.security_audit_log().unwrap();
    let row = log.last().unwrap();
    assert_eq!(row.action, "backup-restore");
    assert_eq!(row.subject, file.file_name().unwrap().to_str().unwrap());
}
