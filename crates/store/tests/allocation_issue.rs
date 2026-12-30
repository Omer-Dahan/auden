use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::tax_allocation::{AllocationStatus, PrintGate, print_gate};
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope, Document};
use chrono::NaiveDate;
use tempfile::TempDir;

const NUMBER: &str = "514000009";

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn new_book(kind: BusinessType) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number.clone(),
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: kind.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, account_type) in [
        (100, AccountType::Asset),
        (200, AccountType::Liability),
        (300, AccountType::Income),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        vat_rate: 1_800,
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
    })
    .unwrap();
    (dir, book)
}

/// A customer marked as a VAT dealer.
fn dealer(book: &BookDb) -> i64 {
    let id = book
        .add_customer(&Customer {
            name: "לקוח".to_owned(),
            kind: CardKind::Customer,
            tax_id: Some(TaxId::from_source("514000009").unwrap()),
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
    book.connection()
        .execute("UPDATE customer SET vat_dealer = 1 WHERE id = ?1", [id])
        .unwrap();
    id
}

fn content(kind: DocumentKind, customer: i64, on: NaiveDate, price: i64) -> DocumentContent {
    DocumentContent {
        kind,
        date: on,
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: price,
            sort_code: None,
            project: None,
        }],
    }
}

fn status(book: &BookDb, document: &Document) -> Option<AllocationStatus> {
    book.tax_allocation(document.id)
        .unwrap()
        .map(|allocation| allocation.status)
}

#[test]
fn issuing_a_numbered_invoice_creates_its_row() {
    let (_dir, book) = new_book(BusinessType::Company);
    let customer = dealer(&book);
    let issue = |kind, on, price| {
        book.add_issued(&content(kind, customer, on, price))
            .unwrap()
    };

    for (kind, on, price, expected) in [
        (
            DocumentKind::TaxInvoice,
            date(5, 31),
            1_000_000,
            AllocationStatus::NotRequired,
        ),
        (
            DocumentKind::TaxInvoice,
            date(5, 31),
            1_000_001,
            AllocationStatus::Pending,
        ),
        (
            DocumentKind::InvoiceReceipt,
            date(6, 1),
            500_000,
            AllocationStatus::NotRequired,
        ),
        (
            DocumentKind::InvoiceReceipt,
            date(6, 1),
            500_001,
            AllocationStatus::Pending,
        ),
    ] {
        let document = issue(kind, on, price);
        assert_eq!(status(&book, &document), Some(expected), "{on} {price}");
    }

    let quote = issue(DocumentKind::Quote, date(6, 1), 500_001);
    assert_eq!(status(&book, &quote), None);
    let pad = book
        .add_pad_invoice(
            &content(DocumentKind::PadInvoice, customer, date(6, 1), 500_001),
            7,
        )
        .unwrap();
    assert_eq!(status(&book, &pad), None);
}

#[test]
fn the_thresholds_are_read_from_the_book() {
    let (_dir, book) = new_book(BusinessType::Company);
    let customer = dealer(&book);
    book.connection()
        .execute(
            "INSERT INTO allocation_threshold (from_date, amount) VALUES ('2026-07-01', 100)",
            [],
        )
        .unwrap();

    let document = book
        .add_issued(&content(
            DocumentKind::TaxInvoice,
            customer,
            date(7, 1),
            101,
        ))
        .unwrap();

    assert_eq!(status(&book, &document), Some(AllocationStatus::Pending));
}

#[test]
fn an_exempt_business_needs_no_number() {
    let (_dir, book) = new_book(BusinessType::Exempt);
    let customer = dealer(&book);

    let document = book
        .add_issued(&content(
            DocumentKind::TaxInvoice,
            customer,
            date(6, 1),
            500_001,
        ))
        .unwrap();

    assert_eq!(
        status(&book, &document),
        Some(AllocationStatus::NotRequired)
    );
}

#[test]
fn a_credit_note_adds_no_row() {
    let (_dir, book) = new_book(BusinessType::Company);
    let customer = dealer(&book);
    let original = book
        .add_issued(&content(
            DocumentKind::TaxInvoice,
            customer,
            date(6, 1),
            500_001,
        ))
        .unwrap();
    let pending = book.tax_allocation(original.id).unwrap();

    book.add_credit_note(&original, date(6, 2), CreditScope::Amount(10_000))
        .unwrap();

    let rows: i64 = book
        .connection()
        .query_row("SELECT COUNT(*) FROM allocation", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    assert!(matches!(
        print_gate(pending.as_ref()),
        PrintGate::Blocked(_)
    ));
}
