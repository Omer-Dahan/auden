use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::{BookLineId, ReconError, Reconciliation};
use auden_core::business::{Business, BusinessType, VatStatus};
use auden_core::cash_book::{CashKind, CashRow};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{BankAccount, BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BANK: u32 = 120;
const SALES: u32 = 700;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn new_book(kind: BusinessType) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: auden_core::business::BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number.clone(),
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [(BANK, AccountType::Asset), (SALES, AccountType::Income)] {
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
    book.open_bank_account(ACCOUNT, BANK, "").unwrap();
    (dir, book)
}

/// Posts money into the bank and returns the bank's line of the entry.
fn receive(book: &BookDb, number: u32, day: u32, amount: i64) -> BookLineId {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    let posted = book
        .post_entry(&JournalEntry {
            date: date(day),
            reference: "הפקדה".to_owned(),
            number,
            description: String::new(),
            status: EntryStatus::Open,
            lines: vec![line(BANK, Side::Debit), line(SALES, Side::Credit)],
        })
        .unwrap();
    BookLineId::Journal {
        entry: posted.id,
        line: 1,
    }
}

fn statement(book: &BookDb, day: u32, amount: i64) -> i64 {
    book.add_statement_row(
        ACCOUNT,
        &StatementEntry {
            value_date: date(day),
            amount,
            reference: String::new(),
            description: String::new(),
        },
    )
    .unwrap()
}

fn report(book: &BookDb, day: u32) -> Reconciliation {
    book.bank_reconciliation(ACCOUNT, date(day)).unwrap()
}

fn unmatched(report: &Reconciliation) -> (Vec<BookLineId>, Vec<i64>) {
    (
        report.unmatched_book.iter().map(|line| line.id).collect(),
        report
            .unmatched_statement
            .iter()
            .map(|row| row.id)
            .collect(),
    )
}

#[test]
fn a_full_match_leaves_nothing_open_and_records_who_and_when() {
    let (_dir, book) = new_book(BusinessType::Company);
    let line = receive(&book, 1, 5, 10_000);
    let row = statement(&book, 7, 10_000);

    let id = book.match_bank_line(ACCOUNT, line, row, 3, "dana").unwrap();

    let found = &book.bank_matches().unwrap()[0];
    assert_eq!(
        (found.id, found.book_line, found.statement_row),
        (id, line, row)
    );
    assert_eq!(found.user, "dana");
    assert!(!found.at.is_empty());
    assert!(book.bank_page(ACCOUNT, date(1), date(31)).unwrap()[0].matched);
    let done = report(&book, 31);
    assert_eq!(unmatched(&done), (vec![], vec![]));
    assert_eq!(done.difference(), Ok(0));
    // Before the bank saw the money, the book line was still open.
    let early = report(&book, 6);
    assert_eq!(unmatched(&early), (vec![line], vec![]));
    assert_eq!(early.difference(), Ok(10_000));
    assert_eq!(early.unexplained(), Ok(0));
}

#[test]
fn a_partial_match_shows_the_open_lines_and_the_difference() {
    let (_dir, book) = new_book(BusinessType::Company);
    let matched = receive(&book, 1, 5, 10_000);
    let open = receive(&book, 2, 6, 2_500);
    let paid = statement(&book, 5, 10_000);
    let fee = statement(&book, 8, -300);
    book.match_bank_line(ACCOUNT, matched, paid, 0, "dana")
        .unwrap();

    let partial = report(&book, 31);

    assert_eq!(partial.book_balance, 12_500);
    assert_eq!(partial.statement_balance, 9_700);
    assert_eq!(partial.difference(), Ok(2_800));
    assert_eq!(partial.unexplained(), Ok(0));
    assert_eq!(unmatched(&partial), (vec![open], vec![fee]));
}

#[test]
fn unmatching_restores_both_lines_and_is_logged() {
    let (_dir, book) = new_book(BusinessType::Company);
    let line = receive(&book, 1, 5, 10_000);
    let row = statement(&book, 5, 10_000);
    let before = report(&book, 31);
    let id = book.match_bank_line(ACCOUNT, line, row, 0, "dana").unwrap();

    book.unmatch_bank_line(id, "noa", "הותאם בטעות").unwrap();

    assert_eq!(report(&book, 31), before);
    assert_eq!(unmatched(&before), (vec![line], vec![row]));
    assert!(!book.bank_page(ACCOUNT, date(1), date(31)).unwrap()[0].matched);
    assert!(book.bank_matches().unwrap().is_empty());
    let log: Vec<_> = book
        .bank_match_audit_log()
        .unwrap()
        .into_iter()
        .map(|entry| (entry.action, entry.user, entry.match_id, entry.reason))
        .collect();
    assert_eq!(
        log,
        [
            ("match".to_owned(), "dana".to_owned(), id, String::new()),
            (
                "unmatch".to_owned(),
                "noa".to_owned(),
                id,
                "הותאם בטעות".to_owned()
            ),
        ]
    );
    assert!(matches!(
        book.unmatch_bank_line(id, "noa", "הותאם בטעות"),
        Err(StoreError::Recon(ReconError::UnknownMatch(_)))
    ));
    book.match_bank_line(ACCOUNT, line, row, 0, "noa").unwrap();
}

#[test]
fn wrong_amounts_far_dates_and_second_matches_are_refused() {
    let (_dir, book) = new_book(BusinessType::Company);
    let line = receive(&book, 1, 5, 10_000);
    let other = statement(&book, 5, -10_000);
    let late = statement(&book, 9, 10_000);
    let attempt = |row, window| book.match_bank_line(ACCOUNT, line, row, window, "dana");

    assert!(matches!(
        attempt(other, 3),
        Err(StoreError::Recon(ReconError::AmountMismatch))
    ));
    assert!(matches!(
        attempt(late, 3),
        Err(StoreError::Recon(ReconError::OutsideWindow {
            days: 4,
            window: 3
        }))
    ));
    attempt(late, 4).unwrap();
    assert!(matches!(
        attempt(late, 4),
        Err(StoreError::Recon(ReconError::BookLineMatched(_)))
    ));
    // The books may not change under a match.
    assert!(
        book.connection()
            .execute("DELETE FROM journal_line", [])
            .is_err()
    );
}

#[test]
fn a_single_entry_business_matches_its_cash_book_rows() {
    let (_dir, book) = new_book(BusinessType::Licensed);
    let id = book
        .add_cash_row(&CashRow {
            date: date(3),
            description: "ציוד".to_owned(),
            kind: CashKind::Expense,
            amount: 4_000,
            vat_rate: 0,
            vat_amount: 0,
            withholding: 0,
            reference: "9".to_owned(),
        })
        .unwrap();
    let row = statement(&book, 4, -4_000);
    assert_eq!(report(&book, 31).book_balance, -4_000);

    let line: BookLineId = format!("c{id}").parse().unwrap();
    book.match_bank_line(ACCOUNT, line, row, 1, "dana").unwrap();

    let done = report(&book, 31);
    assert_eq!(unmatched(&done), (vec![], vec![]));
    assert_eq!(done.difference(), Ok(0));
}
