use std::path::Path;
use std::process::Command;

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent, ReceiptError};
use auden_store::{Allocation, BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn card(book: &BookDb, name: &str) -> i64 {
    book.add_customer(&Customer {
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
    })
    .unwrap()
}

/// An exempt dealer, so a document total equals its line price. Holds one proforma of 500.00.
fn new_book() -> (TempDir, BookDb, i64) {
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
    let customer = card(&book, "דנה");
    proforma(&book, customer, 50_000);
    (dir, book, customer)
}

fn proforma(book: &BookDb, customer: i64, price: i64) {
    book.add_issued(&DocumentContent {
        kind: DocumentKind::Proforma,
        date: date(1),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: price,
            sort_code: None,
        }],
    })
    .unwrap();
}

fn cash(customer: i64, amount: i64) -> ReceiptContent {
    ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    }
}

fn close(number: u32, amount: i64) -> Allocation {
    Allocation {
        kind: DocumentKind::Proforma,
        number,
        amount,
    }
}

fn balances(book: &BookDb, customer: i64) -> Vec<i64> {
    let open = book.open_documents(customer).unwrap();
    open.iter().map(|document| document.balance).collect()
}

#[test]
fn allocation_reduces_the_open_balance() {
    let (_dir, book, customer) = new_book();

    book.add_receipt(&cash(customer, 20_000), &[close(1, 20_000)])
        .unwrap();
    assert_eq!(balances(&book, customer), [30_000]);

    book.add_receipt(&cash(customer, 30_000), &[close(1, 30_000)])
        .unwrap();
    assert!(balances(&book, customer).is_empty());
    assert_eq!(book.customer_credit(customer).unwrap(), 0);
}

#[test]
fn rejects_over_allocation_and_stores_nothing() {
    let (_dir, book, customer) = new_book();
    proforma(&book, customer, 10_000);

    let beyond_receipt = book
        .add_receipt(
            &cash(customer, 15_000),
            &[close(1, 10_000), close(2, 6_000)],
        )
        .unwrap_err();
    assert!(matches!(
        beyond_receipt,
        StoreError::Receipt(ReceiptError::ExceedsReceipt { .. })
    ));
    assert!(beyond_receipt.to_string().contains("50.00"));

    let beyond_balance = book
        .add_receipt(&cash(customer, 90_000), &[close(2, 10_001)])
        .unwrap_err();
    assert!(matches!(
        beyond_balance,
        StoreError::Receipt(ReceiptError::ExceedsBalance { .. })
    ));

    assert_eq!(balances(&book, customer), [50_000, 10_000]);
    assert_eq!(book.customer_credit(customer).unwrap(), 0);
    // The rejected receipts took no number.
    let receipt = book.add_receipt(&cash(customer, 100), &[]).unwrap();
    assert_eq!(receipt.number, 1);
}

#[test]
fn unallocated_remainder_stays_as_credit_and_can_close_later() {
    let (_dir, book, customer) = new_book();

    let receipt = book
        .add_receipt(&cash(customer, 80_000), &[close(1, 50_000)])
        .unwrap();
    assert_eq!(receipt.unallocated, 30_000);
    assert_eq!(book.customer_credit(customer).unwrap(), 30_000);

    proforma(&book, customer, 40_000);
    let receipt = book
        .close_documents(receipt.number, &[close(2, 30_000)])
        .unwrap();
    assert_eq!(receipt.unallocated, 0);
    assert_eq!(balances(&book, customer), [10_000]);
}

#[test]
fn rejects_closing_a_document_of_another_customer() {
    let (_dir, book, _) = new_book();
    let other = card(&book, "יוסי");

    let err = book
        .add_receipt(&cash(other, 1_000), &[close(1, 1_000)])
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Receipt(ReceiptError::OtherCustomer(..))
    ));
}

#[test]
fn keeps_every_payment_line() {
    let (_dir, book, customer) = new_book();
    let mut content = cash(customer, 1_000);
    content.payments.push(Payment {
        method: PaymentMethod::Cheque(Cheque {
            bank: 12,
            branch: 600,
            number: 100_234,
            due: date(30),
        }),
        amount: 2_500,
    });
    for method in [PaymentMethod::BankTransfer, PaymentMethod::CreditCard] {
        content.payments.push(Payment {
            method,
            amount: 100,
        });
    }

    let number = book.add_receipt(&content, &[]).unwrap().number;

    let stored = book.receipt(number).unwrap();
    assert_eq!(stored.total, 3_700);
    assert_eq!(stored.content, content);
}

#[test]
fn open_items_ignore_what_is_dated_after_the_report() {
    let (_dir, book, customer) = new_book();
    book.add_receipt(&cash(customer, 20_000), &[close(1, 20_000)])
        .unwrap();

    let balances = |as_of| -> Vec<i64> {
        let items = book.open_items(Some(customer), as_of).unwrap();
        items.iter().map(|item| item.balance).collect()
    };
    assert!(balances(Some(date(1).pred_opt().unwrap())).is_empty());
    assert_eq!(balances(Some(date(4))), [50_000]);
    assert_eq!(balances(Some(date(5))), [30_000]);
    assert_eq!(balances(None), [30_000]);
}

fn auden(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn command_line_adds_lists_and_shows_open_documents() {
    let (dir, book, customer) = new_book();
    drop(book);
    let id = customer.to_string();

    let added = auden(
        dir.path(),
        &[
            "receipt",
            "add",
            "--date",
            "2026-03-05",
            "--customer",
            &id,
            "--pay",
            "cheque|300|12|600|100234|2026-04-01",
            "--close",
            "proforma|1|200",
        ],
    );
    assert!(added.contains("יתרת זכות 100.00"), "{added}");

    let listed = auden(
        dir.path(),
        &[
            "receipt",
            "list",
            "--from",
            "2026-03-01",
            "--to",
            "2026-03-31",
        ],
    );
    assert!(listed.contains("100234"), "{listed}");

    let open = auden(dir.path(), &["doc", "open", "--customer", &id]);
    assert!(open.contains("500.00 | 300.00"), "{open}");

    let balance = auden(
        dir.path(),
        &["report", "customer-balance", "--customer", &id],
    );
    assert!(balance.contains("300.00 ₪"), "{balance}");

    let aged = auden(dir.path(), &["report", "aging", "--to", "2026-04-15"]);
    assert!(aged.contains("פיגור 31-60 ימים"), "{aged}");
    assert!(aged.contains("דנה | 0.00 ₪ | 0.00 ₪ | 300.00 ₪"), "{aged}");
}
