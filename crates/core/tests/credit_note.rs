use std::process::Command;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::credit_note::CreditError;
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::journal::{JournalEntry, JournalLine, account_totals};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    Allocation, BookDb, BookSettings, BusinessDb, CreditScope, PaymentAccounts, StoreError,
};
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

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    let entries = book.list_entries(date(1), date(31)).unwrap();
    for entry in &entries {
        entry.validate().unwrap();
    }
    entries
}

/// Debit less credit of the receivable, VAT and the two income accounts.
fn balances(book: &BookDb) -> [i64; 4] {
    let totals = account_totals(&entries(book)).unwrap();
    [100, 200, 300, 310].map(|code| totals.get(&code).map_or(0, |t| t.debit - t.credit))
}

fn open_balance(book: &BookDb) -> i64 {
    let items = book.open_items(Some(1), None).unwrap();
    items.iter().map(|item| item.balance).sum()
}

fn credit(book: &BookDb, amount: i64) -> Result<auden_store::CreditNote, StoreError> {
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    book.add_credit_note(&original, date(10), CreditScope::Amount(amount))
}

#[test]
fn partial_credit_reverses_only_its_part() {
    let (_dir, book) = book();
    invoice(&book);
    let note = credit(&book, 11_800).unwrap();
    assert_eq!((note.number, note.amount, note.vat), (1, 11_800, 1_800));
    let posted = |account, side, amount| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    assert_eq!(
        entries(&book)[1].lines,
        [
            posted(300, Side::Debit, 3_333),
            posted(310, Side::Debit, 6_667),
            posted(200, Side::Debit, 1_800),
            posted(100, Side::Credit, 11_800),
        ]
    );
    assert_eq!(balances(&book), [23_600, -3_600, -6_667, -13_333]);
    assert_eq!(open_balance(&book), 23_600);
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    assert_eq!(
        (original.credited, original.is_cancelled()),
        (11_800, false)
    );
}

#[test]
fn crediting_the_whole_remainder_cancels_the_document() {
    let (_dir, book) = book();
    invoice(&book);
    // Odd amounts, so that rounding would show if it left anything behind.
    for amount in [1, 3_333, 7, 32_059] {
        credit(&book, amount).unwrap();
    }
    assert_eq!(balances(&book), [0; 4]);
    assert_eq!(open_balance(&book), 0);
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    assert!(original.is_cancelled());
    assert!(book.open_documents(1).unwrap().is_empty());
    // The audit trail stays: the original, its entry and every credit note.
    assert_eq!(entries(&book).len(), 5);
    for sql in ["DELETE FROM document", "DELETE FROM credit_note"] {
        assert!(book.connection().execute(sql, []).is_err(), "{sql}");
    }
}

#[test]
fn rejects_a_credit_above_the_remainder() {
    let (_dir, book) = book();
    invoice(&book);
    credit(&book, 30_000).unwrap();
    let before = entries(&book);
    let error = credit(&book, 5_401).unwrap_err();
    assert!(matches!(
        error,
        StoreError::Credit(CreditError::ExceedsRemainder { .. })
    ));
    assert_eq!(
        error.to_string(),
        "סכום הזיכוי 54.01 גדול מהיתרה שנותרה לזיכוי במסמך 54.00"
    );
    assert!(matches!(
        credit(&book, 0),
        Err(StoreError::Credit(CreditError::NotPositive))
    ));
    assert_eq!(entries(&book), before);
    // A refused credit note takes no number.
    assert_eq!(credit(&book, 5_400).unwrap().number, 2);
}

#[test]
fn credits_whole_lines_once() {
    let (_dir, book) = book();
    let original = invoice(&book);
    let lines = |wanted: &'static [u32]| {
        book.add_credit_note(&original, date(10), CreditScope::Lines(wanted))
    };
    assert_eq!(lines(&[2]).unwrap().amount, 23_600);
    assert_eq!(balances(&book), [11_800, -1_800, -10_000, 0]);
    assert!(matches!(
        lines(&[2]),
        Err(StoreError::Credit(CreditError::LineCredited(2)))
    ));
    assert!(matches!(
        lines(&[3]),
        Err(StoreError::Credit(CreditError::UnknownLine(3)))
    ));
    lines(&[1]).unwrap();
    assert_eq!(balances(&book), [0; 4]);
}

#[test]
fn money_paid_on_a_credited_invoice_becomes_customer_credit() {
    let (_dir, book) = book();
    invoice(&book);
    let paid = ReceiptContent {
        date: date(6),
        customer: 1,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount: 30_000,
        }],
    };
    let closes = |amount| Allocation {
        kind: DocumentKind::TaxInvoice,
        number: 1,
        amount,
    };
    let receipt = book.add_receipt(&paid, &[closes(20_000)]).unwrap();
    credit(&book, 25_400).unwrap();
    assert_eq!(open_balance(&book), 0);
    // 100.00 never allocated and 100.00 paid above what the invoice still asks for.
    assert_eq!(book.customer_credit(1).unwrap(), 20_000);
    assert!(book.close_documents(receipt.number, &[closes(1)]).is_err());
}

#[test]
fn command_line_issues_a_credit_note() {
    let (dir, book) = book();
    invoice(&book);
    let output = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
        .args(["--", "--db"])
        .arg(dir.path().join("auden.db"))
        .args(["--book", BUSINESS, "doc", "credit", "--ref", "invoice", "1"])
        .args(["--amount", "35400", "--date", "2026-03-10"])
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        printed.contains("הופקה חשבונית זיכוי מספר 1"),
        "{printed}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(balances(&book), [0; 4]);
}
