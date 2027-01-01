use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::opening::OpeningError;
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 1000;
const CAPITAL: u32 = 3000;
const SALES: u32 = 4000;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn book() -> (TempDir, BookDb) {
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
    for (code, kind) in [
        (CASH, AccountType::Asset),
        (CAPITAL, AccountType::Equity),
        (SALES, AccountType::Income),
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
    (dir, book)
}

fn post(book: &BookDb, reference: &str, on: NaiveDate) -> Result<(), StoreError> {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount: 100,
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
    .map(drop)
}

fn refused<T>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::ClosedPeriod))
}

#[test]
fn a_closed_year_refuses_writes_until_it_is_reopened() {
    let (_dir, book) = book();
    post(&book, "1", date(2026, 3, 1)).unwrap();
    book.close_year(2026, CAPITAL).unwrap();

    assert!(refused(post(&book, "2", date(2026, 1, 1))));
    assert!(refused(post(&book, "2", date(2026, 12, 31))));
    post(&book, "3", date(2027, 1, 1)).unwrap();
    for sql in [
        "UPDATE journal_entry SET description = 'x' WHERE reference = '1'",
        "UPDATE journal_entry SET date = '2026-05-01' WHERE reference = '3'",
        "UPDATE journal_line SET amount = 7",
        "DELETE FROM journal_line",
        "DELETE FROM journal_entry WHERE reference = '1'",
    ] {
        let error = StoreError::from(book.connection().execute(sql, []).unwrap_err());
        assert!(matches!(error, StoreError::ClosedPeriod), "{sql}: {error}");
    }
    assert!(refused(book.set_opening(2026, CASH, Side::Debit, 1)));

    book.reopen_year(2026, "omer", "חשבונית שנשכחה").unwrap();
    post(&book, "2", date(2026, 12, 31)).unwrap();

    let log = book.year_audit_log().unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].year, log[0].user.as_str(), log[0].reason.as_str()),
        (2026, "omer", "חשבונית שנשכחה")
    );
    assert!(
        book.connection()
            .execute("DELETE FROM year_audit", [])
            .is_err()
    );
}

#[test]
fn reopening_needs_a_closed_latest_year_a_user_and_a_reason() {
    let (_dir, book) = book();
    let error = |result: Result<(), StoreError>| match result {
        Err(StoreError::Opening(error)) => error,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        error(book.reopen_year(2026, "omer", "x")),
        OpeningError::NotClosed(2026)
    );
    book.close_year(2026, CAPITAL).unwrap();
    book.close_year(2027, CAPITAL).unwrap();
    assert_eq!(
        error(book.reopen_year(2026, "omer", "x")),
        OpeningError::LaterYearClosed(2027)
    );
    assert_eq!(
        error(book.reopen_year(2027, " ", "x")),
        OpeningError::EmptyUser
    );
    assert_eq!(
        error(book.reopen_year(2027, "omer", " ")),
        OpeningError::EmptyReason
    );
    assert!(book.year_audit_log().unwrap().is_empty());
}

#[test]
fn the_locked_dates_follow_the_fiscal_year() {
    let (_dir, book) = book();
    let mut profile = book.profile().unwrap();
    profile.fiscal_start_month = 4;
    book.save_profile(&profile).unwrap();
    book.close_year(2026, CAPITAL).unwrap();

    post(&book, "1", date(2026, 3, 31)).unwrap();
    assert!(refused(post(&book, "2", date(2026, 4, 1))));
    assert!(refused(post(&book, "3", date(2027, 3, 31))));
    post(&book, "4", date(2027, 4, 1)).unwrap();

    profile.fiscal_start_month = 1;
    assert!(refused(book.save_profile(&profile)));
}
