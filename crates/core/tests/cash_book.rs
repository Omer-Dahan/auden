use std::path::Path;
use std::process::{Command, Output};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::cash_book::{CashError, CashKind, CashRow, CashTotals, included_vat, year_summary};
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "123456782";

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn row(on: NaiveDate, kind: CashKind, amount: i64) -> CashRow {
    CashRow {
        date: on,
        description: "תנועה".to_owned(),
        kind,
        amount,
        vat_rate: 1800,
        vat_amount: included_vat(amount, 1800).unwrap(),
        withholding: 0,
        reference: "17".to_owned(),
    }
}

fn empty_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    db.add_business(&Business {
        name: "דנה לוי".to_owned(),
        number: number.clone(),
        kind: BusinessType::Licensed,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Licensed.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

#[test]
fn stores_income_and_expense_rows_of_the_asked_year() {
    let (_dir, book) = empty_book();
    let expense = row(date(2026, 3, 2), CashKind::Expense, 5_900);
    let income = CashRow {
        withholding: 500,
        ..row(date(2026, 1, 15), CashKind::Income, 11_800)
    };
    for added in [
        &expense,
        &income,
        &row(date(2025, 12, 31), CashKind::Income, 100),
    ] {
        book.add_cash_row(added).unwrap();
    }

    assert_eq!(book.list_cash_rows(2026).unwrap(), [income, expense]);
}

#[test]
fn summarizes_months_and_year_in_agorot() {
    let rows = [
        row(date(2026, 1, 1), CashKind::Income, 11_800),
        row(date(2026, 1, 31), CashKind::Income, 10_001),
        row(date(2026, 1, 20), CashKind::Expense, 5_900),
        row(date(2026, 2, 1), CashKind::Expense, 2_360),
        row(date(2025, 2, 1), CashKind::Income, 99_999),
    ];

    let summary = year_summary(&rows, 2026).unwrap();

    let january = CashTotals {
        income: 21_801,
        expenses: 5_900,
        vat_collected: 1_800 + 1_526,
        vat_paid: 900,
    };
    let february = CashTotals {
        expenses: 2_360,
        vat_paid: 360,
        ..CashTotals::default()
    };
    assert_eq!(
        summary.months.into_iter().collect::<Vec<_>>(),
        [(1, january), (2, february)]
    );
    assert_eq!(january.net(), 13_475);
    assert_eq!(february.net(), -2_000);
    assert_eq!(
        summary.total,
        CashTotals {
            income: 21_801,
            expenses: 8_260,
            vat_collected: 3_326,
            vat_paid: 1_260,
        }
    );
    assert_eq!(summary.total.net(), 11_475);
}

#[test]
fn takes_vat_out_of_an_inclusive_amount() {
    assert_eq!(included_vat(11_800, 1800), Ok(1_800));
    assert_eq!(included_vat(100, 1700), Ok(15));
    assert_eq!(included_vat(11_800, 0), Ok(0));
}

#[test]
fn rejects_a_negative_amount_and_stores_nothing() {
    let (_dir, book) = empty_book();
    let negative = CashRow {
        amount: -100,
        vat_amount: 0,
        ..row(date(2026, 1, 1), CashKind::Expense, 100)
    };

    let refused = book.add_cash_row(&negative);

    assert!(matches!(
        refused,
        Err(StoreError::Cash(CashError::NonPositiveAmount))
    ));
    assert_eq!(book.list_cash_rows(2026).unwrap(), []);
}

/// The binary belongs to another package, so it is run through cargo.
fn cash(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS, "cash"])
        .args(args)
        .output()
        .unwrap()
}

fn printed(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn command_line_adds_lists_and_summarizes() {
    let (dir, _book) = empty_book();
    let add = |kind, amount| {
        cash(
            dir.path(),
            &[
                "add",
                "--date",
                "2026-04-05",
                "--type",
                kind,
                "--amount",
                amount,
                "--vat-rate",
                "18",
                "--ref",
                "88",
            ],
        )
    };
    printed(add("הכנסה", "118"));
    printed(add("הוצאה", "59"));
    assert!(!add("הכנסה", "-5").status.success());

    let list = printed(cash(dir.path(), &["list", "--year", "2026"]));
    let line = "4 | 2026-04-05 |  | הכנסה | 118.00 | 18.00% | 18.00 | 0.00 | 88";
    assert!(list.contains(line), "{list}");

    let summary = printed(cash(dir.path(), &["summary", "--year", "2026"]));
    for expected in [
        "04/2026 | 118.00 | 59.00 | 18.00 | 9.00 | 50.00",
        "סה\"כ שנתי | 118.00 | 59.00 | 18.00 | 9.00 | 50.00",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
}
