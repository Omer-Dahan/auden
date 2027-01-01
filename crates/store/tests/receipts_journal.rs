use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::DocumentError;
use auden_core::journal::{JournalEntry, JournalLine};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{BookDb, BookSettings, BusinessDb, PaymentAccounts, PostOutcome, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

/// A company with one customer and the accounts 100 to 140, none of them in the settings.
fn new_book() -> (TempDir, BookDb, i64) {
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
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for code in [RECEIVABLE, 110, 120, 130, 140] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: Side::Debit,
            kind: AccountType::Asset,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    let customer = book
        .add_customer(&Customer {
            name: "דנה".to_owned(),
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
    (dir, book, customer)
}

fn set_receivable(book: &BookDb) {
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        ..book.settings().unwrap()
    })
    .unwrap();
}

fn set_payment_accounts(book: &BookDb) {
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        bank: Some(120),
        cheque: Some(130),
        card: Some(140),
    })
    .unwrap();
}

/// Cash twice, a transfer, a cheque and a card: 100.00 in all.
fn receipt(customer: i64) -> ReceiptContent {
    let cheque = Cheque {
        bank: 12,
        branch: 600,
        number: 100_234,
        due: date(30),
    };
    let payments = [
        (PaymentMethod::Cash, 1_000),
        (PaymentMethod::BankTransfer, 2_000),
        (PaymentMethod::Cheque(cheque), 3_000),
        (PaymentMethod::CreditCard, 3_500),
        (PaymentMethod::Cash, 500),
    ];
    ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: payments
            .map(|(method, amount)| Payment { method, amount })
            .to_vec(),
    }
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

fn line(account: u32, side: Side, amount: i64) -> JournalLine {
    JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }
}

#[test]
fn a_saved_receipt_posts_a_balanced_entry() {
    let (_dir, book, customer) = new_book();
    set_receivable(&book);
    set_payment_accounts(&book);

    let saved = book.add_receipt(&receipt(customer), &[]).unwrap();

    let entries = entries(&book);
    assert_eq!(entries.len(), 1);
    entries[0].validate().unwrap();
    assert_eq!(entries[0].reference, "קבלה");
    assert_eq!(entries[0].number, saved.number);
    assert_eq!(
        entries[0].lines,
        [
            line(110, Side::Debit, 1_500),
            line(120, Side::Debit, 2_000),
            line(130, Side::Debit, 3_000),
            line(140, Side::Debit, 3_500),
            line(RECEIVABLE, Side::Credit, saved.total),
        ]
    );
}

#[test]
fn posting_the_same_receipt_again_posts_once() {
    let (_dir, book, customer) = new_book();
    set_receivable(&book);
    set_payment_accounts(&book);
    let number = book.add_receipt(&receipt(customer), &[]).unwrap().number;

    let again = book.post_receipt(number).unwrap();

    assert_eq!(again.outcome, PostOutcome::Unchanged);
    assert_eq!(entries(&book).len(), 1);
}

#[test]
fn a_receipt_saved_without_a_receivable_account_can_be_posted_once_later() {
    let (_dir, book, customer) = new_book();
    let saved = book.add_receipt(&receipt(customer), &[]).unwrap();
    assert!(entries(&book).is_empty());

    set_receivable(&book);
    set_payment_accounts(&book);
    let first = book.post_receipt(saved.number).unwrap();
    let second = book.post_receipt(saved.number).unwrap();

    assert_eq!(first.outcome, PostOutcome::Created);
    assert_eq!(second.outcome, PostOutcome::Unchanged);
    assert_eq!(entries(&book).len(), 1);
    assert_eq!(book.receipt(saved.number).unwrap(), saved);
}

#[test]
fn a_missing_payment_account_stores_nothing() {
    let (_dir, book, customer) = new_book();
    set_receivable(&book);

    let err = book.add_receipt(&receipt(customer), &[]).unwrap_err();

    assert!(matches!(
        err,
        StoreError::Document(DocumentError::MissingSetting("חשבון קופה"))
    ));
    assert!(entries(&book).is_empty());
    set_payment_accounts(&book);
    assert_eq!(book.add_receipt(&receipt(customer), &[]).unwrap().number, 1);
}
