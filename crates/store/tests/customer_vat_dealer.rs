//! The licensed dealer flag of a card: storage, the card file and the open allocations.

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::tax_allocation::AllocationStatus;
use auden_store::{BookDb, BookSettings, BusinessDb, CellEdit, Signature};
use chrono::NaiveDate;
use tempfile::TempDir;

fn new_book(number: &str) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = number.parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn card(name: &str, vat_dealer: Option<bool>) -> Customer {
    Customer {
        name: name.to_owned(),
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
        vat_dealer,
    }
}

fn set_dealer(book: &BookDb, card: i64, value: &str) {
    let cell = CellEdit {
        card,
        field: "vat-dealer".to_owned(),
        value: value.to_owned(),
    };
    let by = Signature {
        user: "omer",
        reason: "עדכון",
    };
    book.edit_customers(&[cell], by).unwrap();
}

fn flag(book: &BookDb, card: i64) -> Option<bool> {
    book.find_customer(card).unwrap().customer.vat_dealer
}

#[test]
fn the_flag_round_trips_through_the_store() {
    let (_dir, book) = new_book("514000009");
    for dealer in [None, Some(true), Some(false)] {
        let id = book.add_customer(&card("לקוח", dealer)).unwrap();
        assert_eq!(flag(&book, id), dealer);
    }

    let id = book.add_customer(&card("אחר", None)).unwrap();
    for (value, expected) in [("כן", Some(true)), ("no", Some(false)), ("", None)] {
        set_dealer(&book, id, value);
        assert_eq!(flag(&book, id), expected);
    }
}

#[test]
fn the_card_file_carries_the_flag_and_the_old_format_still_loads() {
    let (_dir, source) = new_book("514000009");
    source.add_customer(&card("עוסק", Some(true))).unwrap();
    let (_other_dir, target) = new_book("513456780");

    target.copy_cards_from(&source).unwrap();
    assert_eq!(
        target.list_customers().unwrap()[0].customer.vat_dealer,
        Some(true)
    );
    assert!(source.customers_csv().unwrap().contains("עוסק מורשה"));

    // The file as it was before the column: the same one without its last field.
    let dir = tempfile::tempdir().unwrap();
    let files = source.export_foreign(&dir.path().join("out")).unwrap();
    let cards = &files[1];
    let text = std::fs::read_to_string(cards).unwrap();
    let old: String = text
        .lines()
        .map(|line| format!("{}\r\n", line.rsplit_once(',').unwrap().0))
        .collect();
    let old_dir = dir.path().join("old");
    std::fs::create_dir(&old_dir).unwrap();
    std::fs::write(old_dir.join(cards.file_name().unwrap()), old).unwrap();
    let (_old_book_dir, book) = new_book("514000009");
    book.import_foreign(&old_dir).unwrap();
    let loaded = book.list_customers().unwrap();
    assert_eq!(loaded[0].customer.name, "עוסק");
    assert_eq!(loaded[0].customer.vat_dealer, None);
}

#[test]
fn a_pending_invoice_of_a_customer_who_becomes_exempt_needs_no_number() {
    let (_dir, book) = new_book("514000009");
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
    let customer = book.add_customer(&card("לקוח", Some(true))).unwrap();
    let invoice = book
        .add_issued(&DocumentContent {
            kind: DocumentKind::TaxInvoice,
            date: NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            due: None,
            customer,
            notes: String::new(),
            lines: vec![DocumentLine {
                item: None,
                description: "ייעוץ".to_owned(),
                quantity: 1_000,
                unit_price: 600_000,
                sort_code: None,
                project: None,
            }],
        })
        .unwrap();
    let status = || book.tax_allocation(invoice.id).unwrap().unwrap().status;
    assert_eq!(status(), AllocationStatus::Pending);

    set_dealer(&book, customer, "לא");
    assert_eq!(status(), AllocationStatus::NotRequired);
}
