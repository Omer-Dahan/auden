use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    AdminError, Allocation, AuditAction, BookDb, BookSettings, BusinessDb, CloseSource,
    CreditScope, PaymentAccounts, StoreError,
};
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

/// An exempt dealer, so a document total equals its line price.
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
    for (code, account_type) in [
        (100, AccountType::Asset),
        (110, AccountType::Asset),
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
        receivable_account: Some(100),
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        ..PaymentAccounts::default()
    })
    .unwrap();
    (dir, book, customer)
}

fn issue(book: &BookDb, customer: i64, kind: DocumentKind, price: i64) -> u32 {
    book.add_issued(&DocumentContent {
        kind,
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
    .unwrap()
    .number
    .unwrap()
}

fn receipt(book: &BookDb, customer: i64, amount: i64) -> u32 {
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

fn invoice(number: u32, amount: i64) -> Allocation {
    Allocation {
        kind: DocumentKind::TaxInvoice,
        number,
        amount,
    }
}

fn balances(book: &BookDb, customer: i64) -> Vec<(u32, i64)> {
    book.open_documents(customer)
        .unwrap()
        .into_iter()
        .map(|document| (document.number, document.balance))
        .collect()
}

#[test]
fn cancelled_document_keeps_its_number_and_is_reversed() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;
    let number = issue(&book, customer, kind, 50_000);

    let empty = book.cancel_document(kind, number, date(9), "omer", "  ");
    assert!(matches!(
        empty,
        Err(StoreError::Admin(AdminError::EmptyReason))
    ));
    book.cancel_document(kind, number, date(9), "omer", "טעות בלקוח")
        .unwrap();

    let document = book.find_document(kind, number).unwrap();
    assert_eq!(document.number, Some(number));
    assert!(document.is_cancelled());
    assert_eq!(balances(&book, customer), []);
    assert!(book.open_items(None, None).unwrap().is_empty());
    // Before its cancellation it was still due.
    assert_eq!(book.open_items(None, Some(date(8))).unwrap().len(), 1);

    let entries = book.list_entries(date(1), date(31)).unwrap();
    assert_eq!(entries.len(), 2);
    let sides = |index: usize| {
        let mut lines: Vec<(u32, Side, i64)> = entries[index]
            .lines
            .iter()
            .map(|line| (line.account, line.side, line.amount))
            .collect();
        lines.sort();
        lines
    };
    assert_eq!(
        sides(0),
        [(100, Side::Debit, 50_000), (300, Side::Credit, 50_000)]
    );
    assert_eq!(
        sides(1),
        [(100, Side::Credit, 50_000), (300, Side::Debit, 50_000)]
    );
    assert_eq!(entries[1].date, date(9));

    assert_eq!(issue(&book, customer, kind, 100), number + 1);
    let again = book.cancel_document(kind, number, date(9), "omer", "שוב");
    assert!(matches!(
        again,
        Err(StoreError::Admin(AdminError::Cancelled))
    ));
    let receipt = receipt(&book, customer, 100);
    let closing = book.close_manual(
        invoice(number, 100),
        CloseSource::Receipt(receipt),
        "omer",
        "תיקון",
    );
    assert!(matches!(
        closing,
        Err(StoreError::Admin(AdminError::Cancelled))
    ));
}

#[test]
fn reopening_restores_one_allocation_only() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;
    let number = issue(&book, customer, kind, 50_000);
    let first = receipt(&book, customer, 20_000);
    let second = receipt(&book, customer, 30_000);
    for (source, amount) in [(first, 20_000), (second, 30_000)] {
        let source = CloseSource::Receipt(source);
        book.close_manual(invoice(number, amount), source, "omer", "תיקון")
            .unwrap();
    }
    assert_eq!(balances(&book, customer), []);

    let closed = book.cancel_document(kind, number, date(9), "omer", "טעות");
    assert!(matches!(closed, Err(StoreError::Admin(AdminError::Closed))));

    let amount = book
        .reopen_document(kind, number, CloseSource::Receipt(first), "omer", "תיקון")
        .unwrap();
    assert_eq!(amount, 20_000);
    assert_eq!(balances(&book, customer), [(number, 20_000)]);
    assert_eq!(book.receipt(first).unwrap().unallocated, 20_000);
    assert_eq!(book.receipt(second).unwrap().unallocated, 0);
}

#[test]
fn closing_against_a_credit_note_uses_what_was_paid_and_credited() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;
    let paid = issue(&book, customer, kind, 30_000);
    let receipt = receipt(&book, customer, 30_000);
    let source = CloseSource::Receipt(receipt);
    book.close_manual(invoice(paid, 30_000), source, "omer", "תיקון")
        .unwrap();
    let original = book.find_document(kind, paid).unwrap();
    let note = book
        .add_credit_note(&original, date(6), CreditScope::Amount(10_000))
        .unwrap();
    let open = issue(&book, customer, kind, 50_000);
    let credit = CloseSource::CreditNote(note.number);

    let too_much = book.close_manual(invoice(open, 10_001), credit, "omer", "תיקון");
    assert!(too_much.is_err());
    book.close_manual(invoice(open, 10_000), credit, "omer", "תיקון")
        .unwrap();
    assert_eq!(balances(&book, customer), [(open, 40_000)]);
    assert_eq!(book.customer_credit(customer).unwrap(), 0);

    // The money behind the used credit cannot be taken back first.
    let early = book.reopen_document(kind, paid, source, "omer", "תיקון");
    assert!(matches!(
        early,
        Err(StoreError::Admin(AdminError::CreditInUse))
    ));

    book.reopen_document(kind, open, credit, "omer", "תיקון")
        .unwrap();
    assert_eq!(balances(&book, customer), [(open, 50_000)]);
    assert_eq!(book.customer_credit(customer).unwrap(), 10_000);
}

#[test]
fn every_action_is_audited() {
    let (_dir, book, customer) = new_book();
    let kind = DocumentKind::TaxInvoice;
    let number = issue(&book, customer, kind, 50_000);
    let source = CloseSource::Receipt(receipt(&book, customer, 20_000));
    book.close_manual(invoice(number, 20_000), source, "dana", "שולם")
        .unwrap();
    book.reopen_document(kind, number, source, "omer", "טעות")
        .unwrap();
    book.cancel_document(kind, number, date(9), "omer", "עסקה בוטלה")
        .unwrap();

    let log = book.audit_log().unwrap();
    let rows: Vec<_> = log
        .iter()
        .map(|row| (row.user.as_str(), row.action, row.reason.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("dana", AuditAction::Close, "שולם"),
            ("omer", AuditAction::Reopen, "טעות"),
            ("omer", AuditAction::Cancel, "עסקה בוטלה"),
        ]
    );
    assert!(
        log.iter()
            .all(|row| row.kind == kind && row.number == number)
    );
    assert!(
        log.iter()
            .all(|row| chrono::DateTime::parse_from_rfc3339(&row.at).is_ok())
    );
    assert_eq!(log[0].amount, Some(20_000));
    let erase = book.connection().execute("DELETE FROM audit_log", []);
    assert!(erase.is_err());
}
