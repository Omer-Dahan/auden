use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::DocumentKind;
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    AdminError, BookDb, BookSettings, BusinessDb, CloseSource, PaymentAccounts, StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

/// A company with one customer, ready to post receipts and invoices, at 18% VAT.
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
    for code in [RECEIVABLE, 110, 200, 300] {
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
    book.save_settings(&BookSettings {
        vat_rate: 1_800,
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(200),
        income_account: Some(300),
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        ..PaymentAccounts::default()
    })
    .unwrap();
    (dir, book, customer)
}

fn pay(book: &BookDb, customer: i64, amount: i64) -> u32 {
    let content = ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    };
    book.add_receipt(&content, &[]).unwrap().number
}

fn admin_error(result: Result<impl std::fmt::Debug, StoreError>) -> AdminError {
    match result.unwrap_err() {
        StoreError::Admin(err) => err,
        err => panic!("unexpected error: {err}"),
    }
}

#[test]
fn invoice_takes_the_next_number_and_carries_the_payment() {
    let (_dir, book, customer) = new_book();
    let first = pay(&book, customer, 10_000);
    let second = pay(&book, customer, 11_800);

    let invoice = book.invoice_from_payment(first, date(10)).unwrap();
    assert_eq!(invoice.number, Some(1));
    assert_eq!(invoice.content.kind, DocumentKind::InvoiceReceipt);
    // 100.00 has no subtotal whose VAT adds up to it, so the VAT is taken out of the total.
    assert_eq!(
        (
            invoice.totals.subtotal,
            invoice.totals.vat,
            invoice.totals.total
        ),
        (8_475, 1_525, 10_000)
    );
    assert_eq!(book.payment_receipt(&invoice).unwrap(), Some(first));

    let next = book.invoice_from_payment(second, date(10)).unwrap();
    assert_eq!(next.number, Some(2));
}

#[test]
fn receipt_closes_the_invoice() {
    let (_dir, book, customer) = new_book();
    let receipt = pay(&book, customer, 11_800);
    assert_eq!(book.customer_credit(customer).unwrap(), 11_800);

    book.invoice_from_payment(receipt, date(10)).unwrap();

    assert_eq!(book.receipt(receipt).unwrap().unallocated, 0);
    assert_eq!(book.customer_credit(customer).unwrap(), 0);
    assert!(book.open_documents(customer).unwrap().is_empty());
    let balance: i64 = book
        .connection()
        .query_row(
            "SELECT SUM(CASE side WHEN 'debit' THEN amount ELSE -amount END) \
             FROM journal_line WHERE account = ?1",
            [RECEIVABLE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(balance, 0);
}

#[test]
fn converting_a_payment_twice_is_rejected() {
    let (_dir, book, customer) = new_book();
    let receipt = pay(&book, customer, 11_800);
    book.invoice_from_payment(receipt, date(10)).unwrap();

    let again = admin_error(book.invoice_from_payment(receipt, date(11)));
    assert!(matches!(again, AdminError::PaymentInvoiced(1, 1)));
    // Neither reopening the invoice nor cancelling the receipt may free the money under it.
    let reopened = book.reopen_document(
        DocumentKind::InvoiceReceipt,
        1,
        CloseSource::Receipt(receipt),
        "omer",
        "טעות",
    );
    assert!(matches!(
        admin_error(reopened),
        AdminError::PaymentInvoiceReopen(1)
    ));
    let cancelled = book.cancel_receipt(receipt, date(11), "omer", "טעות");
    assert!(matches!(
        admin_error(cancelled),
        AdminError::ReceiptInvoiced(1, 1)
    ));
}

#[test]
fn cancelling_the_invoice_frees_the_payment() {
    let (_dir, book, customer) = new_book();
    let receipt = pay(&book, customer, 11_800);
    book.invoice_from_payment(receipt, date(10)).unwrap();

    book.cancel_document(DocumentKind::InvoiceReceipt, 1, date(11), "omer", "טעות")
        .unwrap();

    assert_eq!(book.receipt(receipt).unwrap().unallocated, 11_800);
    let invoice = book.invoice_from_payment(receipt, date(12)).unwrap();
    assert_eq!(invoice.number, Some(2));
}

#[test]
fn refused_conversions_take_no_number() {
    let (_dir, book, customer) = new_book();
    let receipt = pay(&book, customer, 11_800);

    assert!(book.invoice_from_payment(receipt, date(4)).is_err());
    book.cancel_receipt(receipt, date(6), "omer", "טעות")
        .unwrap();
    assert!(matches!(
        admin_error(book.invoice_from_payment(receipt, date(10))),
        AdminError::ReceiptCancelled(1)
    ));

    let other = pay(&book, customer, 11_800);
    let invoice = book.invoice_from_payment(other, date(10)).unwrap();
    assert_eq!(invoice.number, Some(1));
}
