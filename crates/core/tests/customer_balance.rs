use auden_core::account::{Account, AccountType};
use auden_core::aging::{Bucket, CustomerCredit, aging, balance};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{Allocation, BookDb, BookSettings, BusinessDb, CreditScope, PaymentAccounts};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let kind = BusinessType::Licensed;
    let number = BusinessNumber::parse(BUSINESS, kind).unwrap();
    db.add_business(&Business {
        name: "עסק".to_owned(),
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
    book.add_customer(&Customer {
        name: "לקוח".to_owned(),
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
    for (code, account_type, sort_code) in [
        (100, AccountType::Asset, None),
        (110, AccountType::Asset, None),
        (200, AccountType::Liability, None),
        (300, AccountType::Income, None),
        (310, AccountType::Income, Some(7)),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: account_type.normal_side(),
            kind: account_type,
            sort_code,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        ..PaymentAccounts::default()
    })
    .unwrap();
    (dir, book)
}

/// Two lines, 100.00 to account 300 and 200.00 to account 310: 354.00 with VAT.
fn invoice(book: &BookDb) -> auden_store::Document {
    let line = |unit_price, sort_code| DocumentLine {
        project: None,
        item: None,
        description: "שירות".to_owned(),
        quantity: 1_000,
        unit_price,
        sort_code,
    };
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: date(5),
        due: None,
        customer: 1,
        notes: String::new(),
        lines: vec![line(10_000, None), line(20_000, Some(7))],
    })
    .unwrap()
}

fn receipt(book: &BookDb, day: u32, amount: i64, closes: i64) {
    let content = ReceiptContent {
        date: date(day),
        customer: 1,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    };
    let allocation = Allocation {
        kind: DocumentKind::TaxInvoice,
        number: 1,
        amount: closes,
    };
    let allocations = if closes > 0 {
        vec![allocation]
    } else {
        Vec::new()
    };
    book.add_receipt(&content, &allocations).unwrap();
}

/// The balance of the customer, after checking that the aging total equals it.
fn balance_as_of(book: &BookDb, day: u32) -> i64 {
    let items = book.open_items(Some(1), Some(date(day))).unwrap();
    let credits = book.credits(Some(1), Some(date(day))).unwrap();
    let report = aging(&items, &credits, date(day)).unwrap();
    let total = balance(&items, &credits).unwrap();
    assert_eq!(report.balance, total);
    let aged: i64 = Bucket::ALL.iter().map(|&b| report.totals.get(b)).sum();
    let credit: i64 = report.credits.iter().map(|c| c.amount).sum();
    assert_eq!(aged - credit, total);
    total
}

fn credit_of(amount: i64) -> Vec<CustomerCredit> {
    vec![CustomerCredit {
        customer: 1,
        amount,
    }]
}

#[test]
fn partly_allocated_receipt_lowers_the_balance_and_leaves_credit() {
    let (_dir, book) = book();
    invoice(&book);
    receipt(&book, 10, 15_000, 10_000);

    let items = book.open_items(Some(1), None).unwrap();
    assert_eq!(items[0].balance, 35_400 - 10_000);
    let credits = book.credits(Some(1), None).unwrap();
    assert_eq!(credits, credit_of(5_000));
    assert_eq!(balance(&items, &credits).unwrap(), 35_400 - 15_000);
    assert_eq!(balance_as_of(&book, 31), 20_400);
}

#[test]
fn credit_without_open_documents_makes_the_balance_negative() {
    let (_dir, book) = book();
    receipt(&book, 10, 5_000, 0);
    assert_eq!(balance_as_of(&book, 31), -5_000);
}

#[test]
fn money_closing_a_later_document_is_credit_before_its_date() {
    let (_dir, book) = book();
    invoice(&book);
    receipt(&book, 1, 10_000, 10_000);
    assert_eq!(
        book.credits(None, Some(date(4))).unwrap(),
        credit_of(10_000)
    );
    assert_eq!(balance_as_of(&book, 4), -10_000);
    assert_eq!(balance_as_of(&book, 5), 25_400);
}

#[test]
fn payment_of_a_later_credited_document_counts_from_the_credit_note() {
    let (_dir, book) = book();
    let original = invoice(&book);
    receipt(&book, 6, 35_400, 35_400);
    book.add_credit_note(&original, date(10), CreditScope::Amount(11_800))
        .unwrap();
    assert_eq!(balance_as_of(&book, 9), 0);
    assert_eq!(balance_as_of(&book, 10), -11_800);
    assert_eq!(book.customer_credit(1).unwrap(), 11_800);
}
