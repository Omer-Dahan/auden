use std::path::Path;
use std::process::Command;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, Totals};
use auden_core::report::{Period, balance_side, ledger, trial_balance};
use auden_store::{BookDb, BusinessDb};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const CASH: u32 = 1000;
const BANK: u32 = 1100;
const SALES: u32 = 4000;
const RENT: u32 = 5000;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn march() -> Period {
    Period::new(date(3, 1), date(3, 31)).unwrap()
}

/// An entry moving `amount` agorot from the `credit` account to the `debit` account.
fn entry(
    reference: &str,
    on: NaiveDate,
    debit: u32,
    credit: u32,
    amount: i64,
    status: EntryStatus,
) -> JournalEntry {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: on,
        reference: reference.to_owned(),
        number: 1,
        description: format!("פקודה {reference}"),
        status,
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    }
}

/// A book with entries before, on both ends of, and after March, plus a draft.
/// They are posted out of date order.
fn known_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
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
    for (code, name, kind) in [
        (CASH, "קופה", AccountType::Asset),
        (BANK, "בנק", AccountType::Asset),
        (SALES, "מכירות", AccountType::Income),
        (RENT, "שכירות", AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    use EntryStatus::{Draft, Open};
    for posted in [
        entry("4", date(3, 31), RENT, CASH, 70_000, Open),
        entry("1", date(2, 28), CASH, SALES, 10_000, Open),
        entry("3", date(3, 15), CASH, SALES, 25_050, Open),
        entry("2", date(3, 1), CASH, SALES, 5_000, Open),
        entry("5", date(4, 1), CASH, SALES, 99_900, Open),
        entry("6", date(3, 10), CASH, SALES, 1_234, Draft),
    ] {
        book.post_entry(&posted).unwrap();
    }
    (dir, book)
}

fn all_entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1, 1), date(12, 31)).unwrap()
}

#[test]
fn ledger_runs_a_balance_from_the_opening_one() {
    let (_dir, book) = known_book();

    let report = ledger(CASH, &all_entries(&book), march()).unwrap();

    assert_eq!(report.opening, 10_000);
    let lines: Vec<_> = report
        .lines
        .iter()
        .map(|l| (l.reference.as_str(), l.side, l.amount, l.balance))
        .collect();
    assert_eq!(
        lines,
        [
            ("2", Side::Debit, 5_000, 15_000),
            ("3", Side::Debit, 25_050, 40_050),
            ("4", Side::Credit, 70_000, -29_950),
        ]
    );
    assert_eq!(report.closing, -29_950);
    assert_eq!(balance_side(report.closing), Some(Side::Credit));
    assert_eq!(balance_side(report.opening), Some(Side::Debit));
    assert_eq!(balance_side(0), None);
}

#[test]
fn ledger_without_movement_carries_the_opening_balance() {
    let (_dir, book) = known_book();
    let may = Period::new(date(5, 1), date(5, 31)).unwrap();

    let report = ledger(SALES, &all_entries(&book), may).unwrap();

    assert!(report.lines.is_empty());
    assert_eq!((report.opening, report.closing), (-139_950, -139_950));
}

#[test]
fn trial_balance_debits_equal_credits() {
    let (_dir, book) = known_book();
    let accounts = book.list_accounts().unwrap();

    let report = trial_balance(&accounts, &all_entries(&book), march()).unwrap();

    let rows: Vec<_> = report
        .rows
        .iter()
        .map(|r| (r.code, r.totals.debit, r.totals.credit, r.balance))
        .collect();
    assert_eq!(
        rows,
        [
            (CASH, 30_050, 70_000, -39_950),
            (BANK, 0, 0, 0),
            (SALES, 0, 30_050, -30_050),
            (RENT, 70_000, 0, 70_000),
        ]
    );
    assert_eq!(
        report.totals,
        Totals {
            debit: 100_050,
            credit: 100_050
        }
    );
}

#[test]
fn refuses_a_reversed_period() {
    assert_eq!(
        Period::new(date(3, 2), date(3, 1)),
        Err(JournalError::InvalidPeriod {
            from: date(3, 2),
            to: date(3, 1)
        })
    );
}

/// The binary belongs to another package, so it is run through cargo.
fn report(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS, "report"])
        .args(args)
        .args(["--from", "2026-03-01", "--to", "2026-03-31"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn command_line_prints_both_reports() {
    let (dir, _book) = known_book();

    let ledger = report(dir.path(), &["ledger", "1000"]);
    for expected in [
        "לתקופה 2026-03-01 עד 2026-03-31",
        "יתרת פתיחה: 100.00 ₪ חובה",
        "תאריך | אסמכתא | מספר | תיאור | חובה | זכות | יתרה",
        "2026-03-31 | 4 | 1 | פקודה 4 |  | 700.00 ₪ | 299.50 ₪ זכות",
        "יתרת סגירה: 299.50 ₪ זכות",
    ] {
        assert!(ledger.contains(expected), "{expected}\n{ledger}");
    }

    let trial = report(dir.path(), &["trial-balance"]);
    for expected in [
        "חשבון | שם החשבון | חובה | זכות | יתרה",
        "1100 | בנק | 0.00 ₪ | 0.00 ₪ | 0.00 ₪",
        "סה\"כ | | 1000.50 ₪ | 1000.50 ₪ |",
    ] {
        assert!(trial.contains(expected), "{expected}\n{trial}");
    }
}
