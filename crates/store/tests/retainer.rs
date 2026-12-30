use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::retainer::{Retainer, RetainerError};
use auden_store::{BookDb, BookSettings, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const VAT: u32 = 200;
const INCOME: u32 = 500;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn card(name: &str, kind: CardKind) -> Customer {
    Customer {
        name: name.to_owned(),
        kind,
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

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "ייעוץ בע\"מ".to_owned(),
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
        (RECEIVABLE, AccountType::Asset),
        (VAT, AccountType::Liability),
        (INCOME, AccountType::Income),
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
    book.save_settings(&BookSettings {
        vat_rate: 1_800,
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(VAT),
        income_account: Some(INCOME),
    })
    .unwrap();
    (dir, book)
}

fn customer(book: &BookDb, name: &str) -> i64 {
    book.add_customer(&card(name, CardKind::Customer)).unwrap()
}

fn retainer(customer: i64, amount: i64, day: u32) -> Retainer {
    Retainer {
        customer,
        amount,
        vat_applies: true,
        description: "ליווי חודשי".to_owned(),
        item: None,
        day,
        from: date(1, 1),
        to: None,
    }
}

fn journal_entries(book: &BookDb) -> i64 {
    book.connection()
        .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn run_invoices_every_retainer_of_each_customer() {
    let (_dir, book) = new_book();
    let first = customer(&book, "אלון");
    let second = customer(&book, "ברק");
    book.add_retainer(&retainer(first, 100_000, 10)).unwrap();
    book.add_retainer(&retainer(second, 50_000, 5)).unwrap();
    book.add_retainer(&Retainer {
        vat_applies: false,
        ..retainer(first, 20_000, 20)
    })
    .unwrap();

    let invoices = book.run_retainers(2026, 3).unwrap();

    let made: Vec<_> = invoices
        .iter()
        .map(|i| {
            (
                i.number,
                i.content.date,
                i.content.customer,
                i.totals.subtotal,
                i.totals.vat,
                i.totals.total,
                i.posted,
            )
        })
        .collect();
    assert_eq!(
        made,
        [
            (Some(1), date(3, 5), second, 50_000, 9_000, 59_000, true),
            (Some(2), date(3, 10), first, 100_000, 18_000, 118_000, true),
            (Some(3), date(3, 20), first, 20_000, 0, 20_000, true),
        ]
    );
    assert_eq!(journal_entries(&book), 3);
    let charges = book.list_retainer_charges().unwrap();
    assert_eq!(charges.len(), 3);
    assert_eq!(charges[0].invoice, invoices[1]);
}

#[test]
fn second_run_of_a_month_creates_nothing() {
    let (_dir, book) = new_book();
    let id = customer(&book, "אלון");
    book.add_retainer(&retainer(id, 100_000, 10)).unwrap();
    assert_eq!(book.run_retainers(2026, 3).unwrap().len(), 1);

    assert!(book.run_retainers(2026, 3).unwrap().is_empty());
    assert_eq!(journal_entries(&book), 1);

    // A retainer added later is still charged, and the next month charges both.
    book.add_retainer(&retainer(id, 30_000, 1)).unwrap();
    assert_eq!(book.run_retainers(2026, 3).unwrap().len(), 1);
    assert_eq!(book.run_retainers(2026, 4).unwrap().len(), 2);
}

#[test]
fn inactive_retainer_is_skipped() {
    let (_dir, book) = new_book();
    let id = customer(&book, "אלון");
    book.add_retainer(&Retainer {
        to: Some(date(2, 28)),
        ..retainer(id, 10_000, 10)
    })
    .unwrap();
    book.add_retainer(&Retainer {
        from: date(3, 11),
        ..retainer(id, 20_000, 10)
    })
    .unwrap();

    assert!(book.run_retainers(2026, 3).unwrap().is_empty());
    assert_eq!(journal_entries(&book), 0);
}

#[test]
fn late_day_is_charged_on_the_last_day_of_a_short_month() {
    let (_dir, book) = new_book();
    let id = customer(&book, "אלון");
    book.add_retainer(&retainer(id, 10_000, 31)).unwrap();

    let invoices = book.run_retainers(2026, 2).unwrap();

    assert_eq!(invoices[0].content.date, date(2, 28));
}

#[test]
fn a_failed_run_charges_nothing() {
    let (_dir, book) = new_book();
    let id = customer(&book, "אלון");
    book.add_retainer(&retainer(id, 10_000, 1)).unwrap();
    book.add_retainer(&retainer(id, 10_000, 2)).unwrap();
    // The number the second invoice would get is already taken by a manual entry.
    book.connection()
        .execute_batch(
            "INSERT INTO journal_entry (date, reference, number, description, status) \
             VALUES ('2026-01-01', 'חשבונית מס', 2, '', 'open')",
        )
        .unwrap();

    assert!(matches!(
        book.run_retainers(2026, 3),
        Err(StoreError::EntryConflict { .. })
    ));
    assert!(book.list_retainer_charges().unwrap().is_empty());
    assert_eq!(journal_entries(&book), 1);
}

#[test]
fn invalid_retainers_and_months_are_refused() {
    let (_dir, book) = new_book();
    let id = customer(&book, "אלון");
    let supplier = book.add_customer(&card("ספק", CardKind::Supplier)).unwrap();

    assert!(matches!(
        book.add_retainer(&retainer(id, 10_000, 32)),
        Err(StoreError::Retainer(RetainerError::Day(32)))
    ));
    assert!(matches!(
        book.add_retainer(&retainer(supplier, 10_000, 1)),
        Err(StoreError::Document(_))
    ));
    assert!(matches!(
        book.run_retainers(2026, 13),
        Err(StoreError::Retainer(RetainerError::Month { .. }))
    ));
    assert!(book.list_retainers().unwrap().is_empty());
}
