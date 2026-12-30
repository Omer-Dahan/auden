use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::aging::{Bucket, balance, due_documents, monthly_aging};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{Allocation, BookDb, BookSettings, BusinessDb, CreditScope, PaymentAccounts};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

/// Customers 1 (pays at once) and 2 (pays within 60 days).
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
    for (name, payment_days) in [("אלף", 0), ("בית", 60)] {
        book.add_customer(&Customer {
            name: name.to_owned(),
            kind: CardKind::Customer,
            tax_id: None,
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days,
            withholding: WithholdingRate::default(),
            active: true,
            vat_dealer: None,
        })
        .unwrap();
    }
    for (code, account_type) in [
        (100, AccountType::Asset),
        (110, AccountType::Asset),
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

/// A tax invoice of `net` agorot before 18% VAT.
fn invoice(book: &BookDb, date: NaiveDate, customer: i64, net: i64) -> auden_store::Document {
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date,
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "שירות".to_owned(),
            quantity: 1_000,
            unit_price: net,
            sort_code: None,
        }],
    })
    .unwrap()
}

fn receipt(book: &BookDb, date: NaiveDate, customer: i64, amount: i64, closes: (u32, i64)) {
    let content = ReceiptContent {
        date,
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    };
    let allocation = Allocation {
        kind: DocumentKind::TaxInvoice,
        number: closes.0,
        amount: closes.1,
    };
    book.add_receipt(&content, &[allocation]).unwrap();
}

/// Invoices 1-5. Number 2 is partly paid, number 3 is fully paid and number 4 partly credited.
/// The receipt of number 2 also leaves 10.00 of credit.
fn documents() -> (TempDir, BookDb) {
    let (dir, book) = book();
    invoice(&book, date(1, 10), 1, 10_000);
    invoice(&book, date(2, 1), 2, 20_000);
    invoice(&book, date(2, 20), 1, 30_000);
    let fourth = invoice(&book, date(5, 1), 1, 40_000);
    invoice(&book, date(5, 20), 2, 50_000);
    receipt(&book, date(3, 1), 2, 6_000, (2, 5_000));
    receipt(&book, date(3, 2), 1, 35_400, (3, 35_400));
    book.add_credit_note(&fourth, date(5, 2), CreditScope::Amount(7_200))
        .unwrap();
    (dir, book)
}

#[test]
fn partial_closing_leaves_the_rest_open() {
    let (_dir, book) = documents();
    let open: Vec<_> = book
        .open_entries(None, None)
        .unwrap()
        .iter()
        .map(|e| (e.number, e.total, e.paid, e.credited, e.item.balance))
        .collect();
    assert_eq!(
        open,
        [
            (1, 11_800, 0, 0, 11_800),
            (2, 23_600, 5_000, 0, 18_600),
            (4, 47_200, 0, 7_200, 40_000),
            (5, 59_000, 0, 0, 59_000),
        ]
    );
    let of_second = book.open_entries(Some(2), None).unwrap();
    assert_eq!(
        of_second.iter().map(|e| e.number).collect::<Vec<_>>(),
        [2, 5]
    );
}

#[test]
fn due_documents_are_ordered_by_due_date() {
    let (_dir, book) = documents();
    let listed = |as_of| {
        due_documents(&book.open_entries(None, Some(as_of)).unwrap(), as_of)
            .iter()
            .map(|(e, days)| (e.number, *days))
            .collect::<Vec<_>>()
    };
    // Number 2 is older than number 4 by date and due later than number 1 by its terms.
    assert_eq!(listed(date(5, 31)), [(1, 141), (2, 59), (4, 30)]);
    // Due on the report date is listed with no days overdue, later ones are left out.
    assert_eq!(listed(date(4, 2)), [(1, 82), (2, 0)]);
}

#[test]
fn aging_matrix_totals_equal_the_open_balances() {
    let (_dir, book) = documents();
    let as_of = date(5, 31);
    let items = book.open_items(None, Some(as_of)).unwrap();
    let credits = book.credits(None, Some(as_of)).unwrap();
    let report = monthly_aging(&items, &credits, as_of).unwrap();

    let rows: Vec<_> = report
        .rows
        .iter()
        .map(|&(month, amounts)| (month, amounts.buckets))
        .collect();
    assert_eq!(
        rows,
        [
            ((2026, 1), [0, 0, 0, 0, 11_800]),
            ((2026, 2), [0, 0, 18_600, 0, 0]),
            ((2026, 5), [59_000, 40_000, 0, 0, 0]),
        ]
    );
    let open: i64 = items.iter().map(|item| item.balance).sum();
    let by_rows: i64 = report.rows.iter().map(|row| row.1.total).sum();
    let by_columns: i64 = Bucket::ALL.iter().map(|&b| report.totals.get(b)).sum();
    assert_eq!([by_rows, by_columns, report.totals.total], [open; 3]);

    let balances: i64 = [1, 2]
        .iter()
        .map(|&customer| {
            let items = book.open_items(Some(customer), Some(as_of)).unwrap();
            let credits = book.credits(Some(customer), Some(as_of)).unwrap();
            balance(&items, &credits).unwrap()
        })
        .sum();
    assert_eq!(report.credit, 1_000);
    assert_eq!(report.balance, balances);
}

#[test]
fn command_line_prints_each_report() {
    let (dir, _book) = documents();
    for (args, expected) in [
        (
            &["open-docs", "--customer", "2"][..],
            "בית | חשבונית מס 2 | 2026-02-01 | 236.00 ₪ | 50.00 ₪ | 0.00 ₪ | 186.00 ₪",
        ),
        (
            &["due-docs", "--to", "2026-05-31"],
            "2026-04-02 | 59 | בית | חשבונית מס 2",
        ),
        (
            &["debt-aging", "--to", "2026-05-31"],
            "סה\"כ יתרות לקוחות: 1284.00 ₪",
        ),
    ] {
        let output = Command::new(env!("CARGO"))
            .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .args(["--", "--db"])
            .arg(dir.path().join("auden.db"))
            .args(["--book", BUSINESS, "report"])
            .args(args)
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            printed.contains(expected),
            "{printed}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
