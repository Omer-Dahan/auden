use std::path::Path;
use std::process::{Command, Output};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_store::{BusinessDb, StoreError};
use tempfile::TempDir;

const REGISTERED: &str = "514000009";
const UNKNOWN: &str = "012345674";

fn registry_with_one_business() -> (TempDir, BusinessDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number(REGISTERED),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    (dir, db)
}

fn number(value: &str) -> BusinessNumber {
    value.parse().unwrap()
}

/// The binary belongs to another package, so it is run through cargo.
fn auden(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn creates_a_book_under_books_and_reopens_it() {
    let (dir, db) = registry_with_one_business();
    let path = dir.path().join("books/514000009.auden.db");
    assert_eq!(db.book_path(&number(REGISTERED)).unwrap(), path);
    assert!(!path.exists());

    drop(db.open_book(&number(REGISTERED)).unwrap());
    assert!(path.exists());

    let book = db.open_book(&number(REGISTERED)).unwrap();
    assert_eq!(book.schema_version().unwrap(), 34);
    let mode: String = book
        .connection()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn refuses_a_book_for_an_unknown_number() {
    let (dir, db) = registry_with_one_business();

    let err = db.open_book(&number(UNKNOWN)).unwrap_err();

    assert!(matches!(err, StoreError::BusinessNotFound(_)));
    assert!(!dir.path().join("books").exists());
}

#[test]
fn command_line_creates_a_book_and_rejects_an_unknown_number() {
    let (dir, _db) = registry_with_one_business();

    let init = auden(dir.path(), &["book", "init", REGISTERED]);
    assert!(init.status.success(), "{init:?}");
    let path = auden(dir.path(), &["--book", REGISTERED, "book", "path"]);
    assert!(path.status.success(), "{path:?}");
    let path = String::from_utf8(path.stdout).unwrap();
    assert!(Path::new(path.trim_end()).exists());

    for command in ["init", "path"] {
        let rejected = auden(dir.path(), &["book", command, UNKNOWN]);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        let stderr = String::from_utf8(rejected.stderr).unwrap();
        assert!(stderr.contains("לא נמצא עסק"), "{stderr}");
    }
}
