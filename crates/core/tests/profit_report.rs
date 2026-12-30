use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::item::Item;
use auden_core::profit::{MissingCost, Profit, by_customer, by_document, by_item};
use auden_core::report::Period;
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn period(from: NaiveDate, to: NaiveDate) -> Period {
    Period::new(from, to).unwrap()
}

fn line(item: Option<u32>, quantity: i64, unit_price: i64) -> DocumentLine {
    DocumentLine {
        project: None,
        item,
        description: "שורה".to_owned(),
        quantity,
        unit_price,
        sort_code: None,
    }
}

fn content(
    kind: DocumentKind,
    date: NaiveDate,
    customer: i64,
    lines: Vec<DocumentLine>,
) -> DocumentContent {
    DocumentContent {
        kind,
        date,
        due: None,
        customer,
        notes: String::new(),
        lines,
    }
}

/// Customers 1 and 2 and item 10, which costs 60.00 and sells at 100.00.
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
    for name in ["אלף", "בית"] {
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
        .unwrap();
    }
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
        receivable_account: Some(100),
        vat_account: Some(200),
        income_account: Some(300),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.add_item(&Item {
        number: 10,
        name: "מוצר".to_owned(),
        part_number: String::new(),
        unit: String::new(),
        cost: 6_000,
        price: 10_000,
        vat_code: None,
        group: None,
        active: true,
    })
    .unwrap();

    (dir, book)
}

fn invoice(book: &BookDb, day: u32, customer: i64, lines: Vec<DocumentLine>) {
    let invoice = content(DocumentKind::TaxInvoice, date(3, day), customer, lines);
    book.add_issued(&invoice).unwrap();
}

fn set_cost(book: &BookDb, cost: i64) {
    book.connection()
        .execute("UPDATE item SET cost = ?1 WHERE number = 10", [cost])
        .unwrap();
}

fn march() -> Period {
    period(date(3, 1), date(3, 31))
}

fn profit(revenue: i64, cost: i64) -> Profit {
    Profit { revenue, cost }
}

#[test]
fn a_cost_change_does_not_rewrite_history() {
    let (_dir, book) = book();
    invoice(&book, 1, 1, vec![line(Some(10), 2_000, 10_000)]);
    set_cost(&book, 9_000);
    invoice(&book, 2, 2, vec![line(Some(10), 1_000, 10_000)]);

    let documents = book.profit_documents(march()).unwrap();
    let report = by_document(&documents);
    let rows: Vec<Profit> = report.rows.iter().map(|row| row.1).collect();
    assert_eq!(rows, [profit(20_000, 12_000), profit(10_000, 9_000)]);
    assert_eq!(report.total.profit(), 9_000);
    assert_eq!(by_item(&documents).rows, [(10, profit(30_000, 21_000))]);
    assert_eq!(
        by_customer(&documents).rows,
        [(1, profit(20_000, 12_000)), (2, profit(10_000, 9_000))]
    );
}

#[test]
fn a_line_without_a_cost_is_reported_and_left_out_of_the_total() {
    let (_dir, book) = book();
    invoice(
        &book,
        1,
        1,
        vec![line(Some(10), 1_000, 10_000), line(None, 1_000, 5_000)],
    );
    set_cost(&book, 0);
    invoice(&book, 2, 1, vec![line(Some(10), 1_000, 7_000)]);
    // A later cost does not fill in the line that was issued without one.
    set_cost(&book, 1_000);

    let report = by_document(&book.profit_documents(march()).unwrap());
    assert_eq!(report.total, profit(10_000, 6_000));
    let missing = |number, line_no, revenue| MissingCost {
        label: DocumentKind::TaxInvoice.label().to_owned(),
        number,
        line_no,
        revenue,
    };
    assert_eq!(report.missing, [missing(1, 2, 5_000), missing(2, 1, 7_000)]);
}

#[test]
fn credit_notes_return_revenue_and_cost() {
    let (_dir, book) = book();
    invoice(
        &book,
        1,
        1,
        vec![line(Some(10), 1_000, 10_000), line(Some(10), 2_000, 10_000)],
    );
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    let total = |book: &BookDb| by_customer(&book.profit_documents(march()).unwrap()).total;

    book.add_credit_note(&original, date(3, 2), CreditScope::Lines(&[1]))
        .unwrap();
    assert_eq!(total(&book), profit(20_000, 12_000));
    // A price reduction returns no goods.
    book.add_credit_note(&original, date(3, 3), CreditScope::Amount(5_900))
        .unwrap();
    assert_eq!(total(&book), profit(15_000, 12_000));
    // Crediting the rest cancels the document.
    book.add_credit_note(&original, date(3, 4), CreditScope::Amount(17_700))
        .unwrap();
    assert_eq!(total(&book), profit(0, 0));
}

#[test]
fn cancelling_a_document_with_a_missing_cost_leaves_nothing() {
    let (_dir, book) = book();
    invoice(
        &book,
        1,
        1,
        vec![line(Some(10), 1_000, 10_000), line(None, 1_000, 5_000)],
    );
    let original = book.find_document(DocumentKind::TaxInvoice, 1).unwrap();
    book.add_credit_note(&original, date(3, 2), CreditScope::Amount(17_700))
        .unwrap();

    let report = by_document(&book.profit_documents(march()).unwrap());
    assert_eq!(report.total, profit(0, 0));
}

#[test]
fn command_line_prints_each_report_with_missing_costs() {
    let (dir, book) = book();
    invoice(
        &book,
        1,
        1,
        vec![line(Some(10), 1_000, 10_000), line(None, 1_000, 5_000)],
    );
    for (by, expected) in [
        (
            "doc",
            "2026-03-01 | חשבונית מס 1 | 100.00 ₪ | 60.00 ₪ | 40.00 ₪",
        ),
        ("item", "10 | מוצר | 100.00 ₪ | 60.00 ₪ | 40.00 ₪"),
        ("customer", "אלף | 100.00 ₪ | 60.00 ₪ | 40.00 ₪"),
    ] {
        let output = Command::new(env!("CARGO"))
            .args(["run", "-q", "-p", "auden-cli", "--manifest-path"])
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .args(["--", "--db"])
            .arg(dir.path().join("auden.db"))
            .args(["--book", BUSINESS, "report", "profit", "--by", by])
            .args(["--from", "2026-03-01", "--to", "2026-03-31"])
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            printed.contains("לתקופה 2026-03-01 עד 2026-03-31")
                && printed.contains(expected)
                && printed.contains("חשבונית מס 1 | 2 | 50.00 ₪"),
            "{printed}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
