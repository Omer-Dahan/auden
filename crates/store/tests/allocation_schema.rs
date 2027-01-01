use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::print::Mark;
use auden_store::{BookDb, BusinessDb, PrintSource};
use chrono::{DateTime, NaiveDate};
use tempfile::TempDir;

const NUMBER: &str = "514000009";

fn number() -> BusinessNumber {
    NUMBER.parse().unwrap()
}

fn new_book() -> (TempDir, BusinessDb, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number()).unwrap();
    (dir, db, book)
}

/// A quote does not post to the journal, so it needs no accounts.
fn issue_quote(book: &BookDb) -> i64 {
    let customer = book
        .add_customer(&Customer {
            name: "לקוח א".to_owned(),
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
        })
        .unwrap();
    book.add_issued(&DocumentContent {
        kind: DocumentKind::Quote,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: 10_000,
            sort_code: None,
            project: None,
        }],
    })
    .unwrap()
    .id
}

fn run(book: &BookDb, sql: &str) -> rusqlite::Result<()> {
    book.connection().execute_batch(sql)
}

fn count(book: &BookDb, sql: &str) -> i64 {
    book.connection()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn issued_at(book: &BookDb, id: i64) -> Option<String> {
    book.connection()
        .query_row(
            "SELECT issued_at FROM document WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn printed(book: &BookDb, id: i64) -> String {
    book.print_page(PrintSource::Document(id), Mark::Copy)
        .unwrap()
        .to_html()
}

#[test]
fn a_book_of_the_previous_version_upgrades_and_an_old_document_prints_as_before() {
    let (dir, _db, book) = new_book();
    let id = issue_quote(&book);
    let before = printed(&book, id);
    run(
        &book,
        "DROP TABLE allocation; \
         DROP TABLE allocation_attempt; \
         DROP TABLE allocation_threshold; \
         DROP TABLE expense_allocation; \
         ALTER TABLE document DROP COLUMN issued_at; \
         ALTER TABLE customer DROP COLUMN vat_dealer; \
         ALTER TABLE bank_statement_row DROP COLUMN intake_id; \
         DROP TABLE bank_intake; \
         ALTER TABLE bank_account DROP COLUMN opening_balance; \
         ALTER TABLE bank_account DROP COLUMN opening_date; \
         ALTER TABLE bank_match_audit DROP COLUMN reason; \
         ALTER TABLE bank_match_audit DROP COLUMN window_days; \
         ALTER TABLE journal_line DROP COLUMN value_date; \
             ALTER TABLE journal_line DROP COLUMN second_reference; \
             ALTER TABLE journal_line DROP COLUMN sort_code; \
             DELETE FROM schema_version WHERE version >= 52;",
    )
    .unwrap();
    assert_eq!(book.schema_version().unwrap(), 51);
    drop(book);

    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let book = db.open_book(&number()).unwrap();

    assert_eq!(book.schema_version().unwrap(), 56);
    assert_eq!(printed(&book, id), before);
    assert_eq!(issued_at(&book, id), None);
    assert_eq!(count(&book, "SELECT COUNT(*) FROM allocation"), 0);
    assert_eq!(
        count(
            &book,
            "SELECT COUNT(*) FROM customer WHERE vat_dealer IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        count(
            &book,
            "SELECT amount FROM allocation_threshold WHERE from_date = '2026-06-01'"
        ),
        500_000
    );
}

#[test]
fn issuing_records_the_time_and_it_cannot_change() {
    let (_dir, _db, book) = new_book();
    let id = issue_quote(&book);

    let at = issued_at(&book, id).unwrap();
    assert!(DateTime::parse_from_rfc3339(&at).is_ok(), "{at}");
    assert!(run(&book, "UPDATE document SET issued_at = NULL").is_err());
}

#[test]
fn the_triggers_guard_allocations_and_the_attempt_log() {
    let (_dir, _db, book) = new_book();
    let id = issue_quote(&book);
    run(
        &book,
        &format!(
            "INSERT INTO allocation (document_id, invoice_id, status) \
             VALUES ({id}, 'a', 'pending'); \
             INSERT INTO allocation_attempt (document_id, at, environment, service, phase, body) \
             VALUES ({id}, 'now', 'sandbox', 'approval', 'sent', '');"
        ),
    )
    .unwrap();

    for refused in [
        "UPDATE allocation SET status = 'approved'",
        "UPDATE allocation SET invoice_id = 'b'",
        "UPDATE allocation SET document_id = document_id + 1",
        "DELETE FROM allocation",
        "UPDATE allocation_attempt SET body = 'x'",
        "DELETE FROM allocation_attempt",
    ] {
        assert!(run(&book, refused).is_err(), "{refused}");
    }

    run(
        &book,
        "UPDATE allocation SET status = 'approved', confirmation_number = '123456789', \
         source = 'manual'",
    )
    .unwrap();
    run(
        &book,
        "UPDATE allocation SET confirmation_number = '987654321'",
    )
    .unwrap();
    run(&book, "UPDATE allocation SET source = 'api'").unwrap();
    assert!(
        run(
            &book,
            "UPDATE allocation SET confirmation_number = '111111111'"
        )
        .is_err()
    );
}

#[test]
fn a_new_book_is_still_deletable() {
    let (dir, db, book) = new_book();
    drop(book);

    db.check_deletable(&number()).unwrap();
    db.delete_business(&number()).unwrap();

    assert!(!dir.path().join("books/514000009.auden.db").exists());
}
