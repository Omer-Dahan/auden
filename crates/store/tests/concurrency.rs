use std::path::Path;
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_store::{BookDb, BusinessDb};
use tempfile::TempDir;

const REGISTERED: &str = "514000009";

fn number() -> BusinessNumber {
    REGISTERED.parse().unwrap()
}

fn registry_with_one_business() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    BusinessDb::open(dir.path().join("auden.db"))
        .unwrap()
        .add_business(&Business {
            name: "בנייה בע\"מ".to_owned(),
            number: number(),
            kind: BusinessType::Company,
            address: String::new(),
            phone: String::new(),
            email: String::new(),
            start_year: None,
            active: true,
            vat_status: BusinessType::Company.default_vat_status(),
        })
        .unwrap();
    dir
}

fn open_book(dir: &Path) -> BookDb {
    BusinessDb::open(dir.join("auden.db"))
        .unwrap()
        .open_book(&number())
        .unwrap()
}

#[test]
fn a_second_writer_waits_for_the_first() {
    let dir = registry_with_one_business();
    let first = open_book(dir.path());
    let second = open_book(dir.path());
    for book in [&first, &second] {
        let timeout: u32 = book
            .connection()
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        assert_eq!(timeout, 10_000);
    }
    first
        .connection()
        .execute_batch("CREATE TABLE probe (writer INTEGER); BEGIN IMMEDIATE")
        .unwrap();
    first
        .connection()
        .execute("INSERT INTO probe VALUES (1)", [])
        .unwrap();

    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            second
                .connection()
                .execute("INSERT INTO probe VALUES (2)", [])
        });
        thread::sleep(Duration::from_millis(300));
        first.connection().execute_batch("COMMIT").unwrap();
        writer.join().unwrap().unwrap();
    });

    let rows: u32 = first
        .connection()
        .query_row("SELECT COUNT(DISTINCT writer) FROM probe", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 2);
}

#[test]
fn two_handles_can_migrate_a_fresh_book_at_once() {
    // The collision depends on timing, so it gets several chances to happen.
    for _ in 0..20 {
        let dir = registry_with_one_business();
        let start = Barrier::new(2);
        let open = || {
            let registry = BusinessDb::open(dir.path().join("auden.db")).unwrap();
            start.wait();
            registry.open_book(&number()).unwrap().schema_version()
        };

        thread::scope(|scope| {
            let other = scope.spawn(open);
            let here = open().unwrap();
            assert_eq!(other.join().unwrap().unwrap(), here);
        });
    }
}
