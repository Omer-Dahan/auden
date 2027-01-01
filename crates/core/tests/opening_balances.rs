use std::path::Path;
use std::process::{Command, Output};

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine, Totals};
use auden_core::opening::OpeningError;
use auden_core::report::{OpenedTrialBalance, Period};
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const CASH: u32 = 1000;
const CAPITAL: u32 = 3000;
const SALES: u32 = 4000;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn period(from: NaiveDate, to: NaiveDate) -> Period {
    Period::new(from, to).unwrap()
}

fn book() -> (TempDir, BookDb) {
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
        (CAPITAL, "הון", AccountType::Equity),
        (SALES, "מכירות", AccountType::Income),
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
    (dir, book)
}

/// A cash sale.
fn sell(book: &BookDb, reference: &str, on: NaiveDate, amount: i64) {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    book.post_entry(&JournalEntry {
        date: on,
        reference: reference.to_owned(),
        number: 1,
        description: String::new(),
        status: EntryStatus::Open,
        lines: vec![line(CASH, Side::Debit), line(SALES, Side::Credit)],
    })
    .unwrap();
}

fn open_2026(book: &BookDb) {
    book.set_opening(2026, CASH, Side::Debit, 50_000).unwrap();
    book.set_opening(2026, CAPITAL, Side::Credit, 50_000)
        .unwrap();
}

/// Code, opening and closing balance of every row, after checking that both sides agree.
fn rows(report: &OpenedTrialBalance) -> Vec<(u32, i64, i64)> {
    assert_eq!(report.opening.debit, report.opening.credit);
    assert_eq!(report.totals.debit, report.totals.credit);
    assert_eq!(report.rows.iter().map(|(_, r)| r.balance).sum::<i64>(), 0);
    report
        .rows
        .iter()
        .map(|(opening, row)| (row.code, *opening, row.balance))
        .collect()
}

#[test]
fn unbalanced_set_is_rejected_with_the_difference() {
    let (_dir, book) = book();
    book.set_opening(2026, CASH, Side::Debit, 50_000).unwrap();
    let totals = book
        .set_opening(2026, CAPITAL, Side::Credit, 30_000)
        .unwrap();
    assert_eq!(
        totals,
        Totals {
            debit: 50_000,
            credit: 30_000
        }
    );

    let year = period(date(2026, 1, 1), date(2026, 12, 31));
    let err = book.opened_trial_balance(year).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Opening(OpeningError::Unbalanced { year: 2026, .. })
    ));
    assert!(err.to_string().contains("הפרש 200.00"), "{err}");
    assert!(book.ledger(CASH, year).is_err());
    assert!(book.close_year(2026, CAPITAL).is_err());

    // The refused closing left nothing behind, so the next year can still be typed.
    book.set_opening(2027, CASH, Side::Debit, 1).unwrap();
}

#[test]
fn openings_reach_the_ledger_and_the_trial_balance() {
    let (_dir, book) = book();
    // Already summed up in the typed balances, so not counted twice.
    sell(&book, "1", date(2025, 6, 1), 999);
    open_2026(&book);
    sell(&book, "2", date(2026, 2, 1), 10_000);
    sell(&book, "3", date(2026, 3, 1), 2_000);

    let march = period(date(2026, 3, 1), date(2026, 3, 31));
    let ledger = book.ledger(CASH, march).unwrap();
    assert_eq!((ledger.opening, ledger.closing), (60_000, 62_000));
    assert_eq!(ledger.lines[0].balance, 62_000);

    let report = book.opened_trial_balance(march).unwrap();
    assert_eq!(
        rows(&report),
        [
            (CASH, 60_000, 62_000),
            (CAPITAL, -50_000, -50_000),
            (SALES, -10_000, -12_000),
        ]
    );
}

#[test]
fn first_typed_year_counts_when_the_period_begins_before_it() {
    let (_dir, book) = book();
    open_2026(&book);

    let both = period(date(2025, 1, 1), date(2026, 12, 31));

    assert_eq!(book.ledger(CASH, both).unwrap().opening, 50_000);
}

#[test]
fn closed_year_carries_into_the_next_one() {
    let (_dir, book) = book();
    open_2026(&book);
    sell(&book, "1", date(2026, 2, 1), 10_000);
    sell(&book, "2", date(2026, 12, 31), 500);
    book.close_year(2026, CAPITAL).unwrap();
    sell(&book, "3", date(2027, 1, 1), 70);

    let january = period(date(2027, 1, 1), date(2027, 1, 31));
    let report = book.opened_trial_balance(january).unwrap();

    assert_eq!(
        rows(&report),
        [
            (CASH, 60_500, 60_570),
            (CAPITAL, -60_500, -60_500),
            (SALES, 0, -70),
        ]
    );
    assert_eq!(book.ledger(CASH, january).unwrap().opening, 60_500);
    assert!(matches!(
        book.set_opening(2027, CASH, Side::Debit, 1),
        Err(StoreError::Opening(OpeningError::CarriedYear(2027)))
    ));
}

/// The binary belongs to another package, so it is run through cargo.
fn auden(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.join("auden.db"))
        .args(["--book", BUSINESS])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn command_line_sets_openings_and_prints_them() {
    let (dir, _book) = book();
    let set = |account: &str, side: &str| {
        let output = auden(
            dir.path(),
            &[
                "opening",
                "set",
                "--year",
                "2026",
                "--account",
                account,
                "--amount",
                "50000",
                "--side",
                side,
            ],
        );
        assert!(output.status.success(), "{output:?}");
    };
    let trial = [
        "report",
        "trial-balance",
        "--from",
        "2026-01-01",
        "--to",
        "2026-12-31",
        "--opening",
    ];

    set("1000", "debit");
    let refused = auden(dir.path(), &trial);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("הפרש 500.00"));

    set("3000", "credit");
    let output = auden(dir.path(), &trial);
    let printed = String::from_utf8(output.stdout).unwrap();
    assert!(
        printed.contains("סה\"כ יתרות פתיחה: חובה 500.00 ₪, זכות 500.00 ₪"),
        "{printed}"
    );
}
