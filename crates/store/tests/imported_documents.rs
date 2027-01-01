use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine};
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const SUPPLIER_A: u32 = 200;
const SUPPLIER_B: u32 = 201;
const INPUT_VAT: u32 = 210;
const OFFICE: u32 = 600;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn entry(number: u32, when: NaiveDate, supplier: u32) -> JournalEntry {
    let line = |account, side, amount| JournalLine {
        account,
        side,
        amount,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: when,
        reference: "חשבונית".to_owned(),
        number,
        description: format!("חשבונית ספק {number}"),
        status: EntryStatus::Open,
        lines: vec![
            line(OFFICE, Side::Debit, 10_000),
            line(INPUT_VAT, Side::Debit, 1_800),
            line(supplier, Side::Credit, 11_800),
        ],
    }
}

/// Three imported documents, two in March and one in April, and one entry typed by hand.
fn small_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [
        (SUPPLIER_A, AccountType::Liability),
        (SUPPLIER_B, AccountType::Liability),
        (INPUT_VAT, AccountType::Asset),
        (OFFICE, AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    for (number, when, supplier) in [
        (1, date(3, 20), SUPPLIER_A),
        (2, date(3, 5), SUPPLIER_B),
        (3, date(4, 1), SUPPLIER_A),
        (4, date(3, 10), SUPPLIER_A),
    ] {
        book.post_entry(&entry(number, when, supplier)).unwrap();
        if number != 4 {
            book.attach_imported_document(
                "חשבונית",
                number,
                supplier,
                &format!("scans/{number}.pdf"),
            )
            .unwrap();
        }
    }
    (dir, book)
}

#[test]
fn imported_documents_report_filters_by_period_and_account() {
    let (_dir, book) = small_book();

    let march = book
        .imported_documents(date(3, 1), date(3, 31), 0..=u32::MAX)
        .unwrap();
    let numbers: Vec<u32> = march.iter().map(|row| row.number).collect();
    assert_eq!(numbers, [2, 1]);
    assert_eq!(march[0].account, SUPPLIER_B);
    assert_eq!(march[0].contra, [INPUT_VAT, OFFICE]);
    assert_eq!(march[0].amount, 11_800);
    assert_eq!(march[0].image, "scans/2.pdf");
    assert_eq!(march[0].status, EntryStatus::Open);

    let supplier_a = book
        .imported_documents(date(1, 1), date(12, 31), SUPPLIER_A..=SUPPLIER_A)
        .unwrap();
    let numbers: Vec<u32> = supplier_a.iter().map(|row| row.number).collect();
    assert_eq!(numbers, [1, 3]);

    assert!(matches!(
        book.imported_documents(date(4, 1), date(3, 1), 0..=u32::MAX),
        Err(StoreError::Journal(JournalError::InvalidPeriod { .. }))
    ));
}

#[test]
fn imported_entries_report_lists_a_month_by_number() {
    let (_dir, book) = small_book();

    let march = book.imported_document_entries(2026, 3, 1..=99).unwrap();
    let numbers: Vec<u32> = march.iter().map(|row| row.entry.number).collect();
    assert_eq!(numbers, [1, 2]);
    assert_eq!(march[0].image, "scans/1.pdf");
    assert_eq!(
        march[0].entry.lines,
        entry(1, date(3, 20), SUPPLIER_A).lines
    );

    let second = book.imported_document_entries(2026, 3, 2..=2).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].entry.number, 2);

    assert!(
        book.imported_document_entries(2025, 3, 1..=99)
            .unwrap()
            .is_empty()
    );
    assert!(book.imported_document_entries(2026, 13, 1..=99).is_err());
}

#[test]
fn attaching_an_image_is_checked() {
    let (_dir, book) = small_book();
    let attach =
        |number, account, image| book.attach_imported_document("חשבונית", number, account, image);

    assert!(matches!(
        attach(4, SUPPLIER_A, "  "),
        Err(StoreError::EmptyImage)
    ));
    assert!(matches!(
        attach(9, SUPPLIER_A, "a.pdf"),
        Err(StoreError::EntryNotFound { number: 9, .. })
    ));
    assert!(matches!(
        attach(4, SUPPLIER_B, "a.pdf"),
        Err(StoreError::AccountNotInEntry(SUPPLIER_B))
    ));
    assert!(matches!(
        attach(1, SUPPLIER_A, "other.pdf"),
        Err(StoreError::ImageAlreadyAttached)
    ));
}
