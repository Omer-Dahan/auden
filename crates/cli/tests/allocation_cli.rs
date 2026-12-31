//! The allocation commands, run through the built binary.

use std::path::{Path, PathBuf};
use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_store::{BookDb, BookSettings, BusinessDb};
use chrono::NaiveDate;
use tempfile::TempDir;

const NUMBER: &str = "514000009";
const CONFIRMATION: &str = "20260610123456789012345678";

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

/// A company with one VAT dealer customer and no documents.
fn new_book() -> (TempDir, PathBuf, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auden.db");
    let db = BusinessDb::open(&path).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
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
    for (code, kind) in [
        (100, AccountType::Asset),
        (200, AccountType::Liability),
        (300, AccountType::Income),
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
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
    })
    .unwrap();
    let customer = book
        .add_customer(&Customer {
            name: "לקוח".to_owned(),
            kind: CardKind::Customer,
            tax_id: Some(TaxId::from_source(NUMBER).unwrap()),
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 0,
            withholding: WithholdingRate::default(),
            active: true,
            vat_dealer: Some(true),
        })
        .unwrap();
    (dir, path, book, customer)
}

/// Issues a tax invoice and returns its document id.
fn invoice(book: &BookDb, customer: i64, on: NaiveDate, price: i64) -> i64 {
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: on,
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: price,
            sort_code: None,
            project: None,
        }],
    })
    .unwrap()
    .id
}

fn run(path: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(path)
        .args(["--book", NUMBER, "allocation"])
        .args(args)
        .output()
        .unwrap();
    if output.status.success() {
        Ok(String::from_utf8(output.stdout).unwrap())
    } else {
        Err(String::from_utf8(output.stderr).unwrap())
    }
}

fn audited(book: &BookDb, action: &str) -> Vec<String> {
    book.security_audit_log()
        .unwrap()
        .into_iter()
        .filter(|row| row.action == action)
        .map(|row| row.subject)
        .collect()
}

#[test]
fn a_manual_number_is_stored_and_stays_correctable() {
    let (_dir, path, book, customer) = new_book();
    let id = invoice(&book, customer, date(6, 10), 800_000);
    let shown = run(&path, &["show", "invoice", "1"]).unwrap();
    assert!(shown.contains("ממתין למספר הקצאה"), "{shown}");

    assert!(run(&path, &["set", "invoice", "1", "123"]).is_err());
    run(&path, &["set", "invoice", "1", CONFIRMATION]).unwrap();
    run(&path, &["set", "invoice", "1", "987654321"]).unwrap();

    let shown = run(&path, &["show", "invoice", "1"]).unwrap();
    assert!(shown.contains("מספר הקצאה: 987654321"), "{shown}");
    let kind = DocumentKind::TaxInvoice.code();
    assert_eq!(
        audited(&book, "allocation-set"),
        [
            format!("{kind} 1 - -> {CONFIRMATION}"),
            format!("{kind} 1 {CONFIRMATION} -> 987654321"),
        ]
    );
    let stored = book.tax_allocation(id).unwrap().unwrap();
    assert_eq!(stored.confirmation_number.unwrap().as_str(), "987654321");
}

#[test]
fn a_number_from_another_source_is_locked() {
    let (_dir, path, book, customer) = new_book();
    let id = invoice(&book, customer, date(6, 10), 800_000);
    book.connection()
        .execute(
            "UPDATE allocation SET status = 'approved', confirmation_number = '111111111', \
             source = 'api' WHERE document_id = ?1",
            [id],
        )
        .unwrap();

    let error = run(&path, &["set", "invoice", "1", CONFIRMATION]).unwrap_err();

    assert!(error.contains("לא הוזן ידנית"), "{error}");
    assert!(audited(&book, "allocation-set").is_empty());
}

#[test]
fn an_invoice_that_was_never_checked_takes_a_number() {
    let (_dir, path, book, customer) = new_book();
    book.add_pad_invoice(
        &DocumentContent {
            kind: DocumentKind::PadInvoice,
            date: date(6, 10),
            due: None,
            customer,
            notes: String::new(),
            lines: vec![DocumentLine {
                item: None,
                description: "ייעוץ".to_owned(),
                quantity: 1_000,
                unit_price: 800_000,
                sort_code: None,
                project: None,
            }],
        },
        7,
    )
    .unwrap();

    // A pad invoice is not a kind that carries a number.
    let kind = DocumentKind::PadInvoice.code();
    assert!(run(&path, &["set", kind, "7", CONFIRMATION]).is_err());

    let id = invoice(&book, customer, date(6, 11), 100);
    book.connection()
        .execute_batch("DROP TRIGGER allocation_delete; DELETE FROM allocation;")
        .unwrap();
    assert!(
        run(&path, &["show", "invoice", "1"])
            .unwrap()
            .contains("לא נבדק")
    );
    run(&path, &["set", "invoice", "1", CONFIRMATION]).unwrap();
    assert!(book.tax_allocation(id).unwrap().is_some());
}

#[test]
fn the_list_puts_pending_invoices_first() {
    let (_dir, path, book, customer) = new_book();
    invoice(&book, customer, date(6, 1), 800_000);
    invoice(&book, customer, date(6, 2), 800_000);
    invoice(&book, customer, date(6, 3), 100);
    run(&path, &["set", "invoice", "1", CONFIRMATION]).unwrap();

    let listed = run(&path, &["list"]).unwrap();

    let dates: Vec<&str> = listed
        .lines()
        .map(|line| line.split('\t').nth(1).unwrap())
        .collect();
    // The third needs no number and is left out.
    assert_eq!(dates, ["2026-06-02", "2026-06-01"], "{listed}");
}

#[test]
fn cancelling_and_reversing_cancel_the_invoice() {
    let (_dir, path, book, customer) = new_book();
    for (number, choice) in [("1", "cancel"), ("2", "reverse")] {
        let id = invoice(&book, customer, date(6, 10), 800_000);
        let args = ["decide", "invoice", number, "--choice", choice];
        assert!(run(&path, &args).is_err(), "a reason is required");
        assert!(run(&path, &[&args[..], &["--reason", " "]].concat()).is_err());

        run(&path, &[&args[..], &["--reason", "סורב"]].concat()).unwrap();

        assert!(book.document(id).unwrap().is_cancelled());
        let shown = run(&path, &["show", "invoice", number]).unwrap();
        assert!(shown.contains(choice), "{shown}");
        assert!(run(&path, &["set", "invoice", number, CONFIRMATION]).is_err());
    }
    assert_eq!(audited(&book, "allocation-decide").len(), 2);
}

#[test]
fn going_on_without_a_number_may_still_end_in_a_hearing() {
    let (_dir, path, book, customer) = new_book();
    let id = invoice(&book, customer, date(6, 10), 800_000);
    let decide = |choice| {
        run(
            &path,
            &[
                "decide", "invoice", "1", "--choice", choice, "--reason", "סורב",
            ],
        )
    };

    decide("continue").unwrap();
    assert!(decide("continue").is_err());
    decide("hearing").unwrap();
    assert!(!book.document(id).unwrap().is_cancelled());

    // The hearing went through, and the number arrived.
    run(&path, &["set", "invoice", "1", CONFIRMATION]).unwrap();
    assert!(decide("cancel").is_err());
}

#[test]
fn a_threshold_can_be_added_and_replaced() {
    let (_dir, path, book, customer) = new_book();
    for amount in ["100", "2500.50"] {
        run(
            &path,
            &["set-threshold", "--from", "2027-01-01", "--amount", amount],
        )
        .unwrap();
    }

    let listed = run(&path, &["thresholds"]).unwrap();

    assert!(listed.contains("2027-01-01\t2500.50"), "{listed}");
    assert_eq!(listed.lines().count(), 5, "{listed}");
    let next_year = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
    let id = invoice(&book, customer, next_year, 250_000);
    let status = book.tax_allocation(id).unwrap().unwrap().status;
    assert_eq!(status.code(), "not_required");
}
