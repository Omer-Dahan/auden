use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::{BankError, StatementEntry};
use auden_core::bank_recon::{BookLineId, MAX_WINDOW_DAYS, ReconError};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::deposit::DepositError;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::Period;
use auden_core::search::TextFilter;
use auden_store::{BankAccount, BankOpening, BookDb, BusinessDb, Signature, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BANK: u32 = 120;
const OTHER_BANK: u32 = 130;
const SALES: u32 = 700;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};
const SECOND: BankAccount = BankAccount {
    bank: 10,
    branch: 800,
    number: 9,
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn number() -> BusinessNumber {
    "514000009".parse().unwrap()
}

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number()).unwrap();
    for (code, kind) in [
        (BANK, AccountType::Asset),
        (OTHER_BANK, AccountType::Asset),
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
    book.open_bank_account(ACCOUNT, BANK, "").unwrap();
    (dir, book)
}

fn receive(book: &BookDb, number: u32, day: u32, amount: i64) -> i64 {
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
        date: date(day),
        reference: "הפקדה".to_owned(),
        number,
        description: String::new(),
        status: EntryStatus::Open,
        lines: vec![line(BANK, Side::Debit), line(SALES, Side::Credit)],
    })
    .unwrap()
    .id
}

fn bank_line(entry: i64) -> BookLineId {
    BookLineId::Journal { entry, line: 1 }
}

fn row(day: u32, amount: i64) -> StatementEntry {
    StatementEntry {
        value_date: date(day),
        amount,
        reference: String::new(),
        description: String::new(),
    }
}

fn statement(book: &BookDb, day: u32, amount: i64) -> i64 {
    book.add_statement_row(ACCOUNT, &row(day, amount)).unwrap()
}

#[test]
fn the_day_window_is_capped_and_kept_in_the_audit_log() {
    let (_dir, book) = new_book();
    let line = bank_line(receive(&book, 1, 5, 100));
    let paid = statement(&book, 5, 100);

    assert!(matches!(
        book.match_bank_line(ACCOUNT, line, paid, MAX_WINDOW_DAYS + 1, "dana"),
        Err(StoreError::Recon(ReconError::WindowTooWide(_)))
    ));
    book.match_bank_line(ACCOUNT, line, paid, 7, "dana")
        .unwrap();

    assert_eq!(book.bank_match_audit_log().unwrap()[0].window, Some(7));
}

#[test]
fn a_bank_account_needs_a_known_bank_and_a_ledger_account_of_its_own() {
    let (_dir, book) = new_book();
    let unknown = BankAccount { bank: 99, ..SECOND };

    assert!(matches!(
        book.add_bank_account(unknown, OTHER_BANK),
        Err(StoreError::Bank(BankError::UnknownBank(99)))
    ));
    assert!(matches!(
        book.add_bank_account(SECOND, BANK),
        Err(StoreError::Deposit(DepositError::LedgerInUse(BANK)))
    ));
    book.add_bank_account(SECOND, OTHER_BANK).unwrap();
    assert!(
        book.list_bank_accounts()
            .unwrap()
            .iter()
            .all(|card| !card.shared_ledger)
    );

    // A book from before the rule keeps both accounts and is told about it.
    book.connection()
        .execute("UPDATE bank_account SET account = ?1", [BANK])
        .unwrap();
    assert!(
        book.list_bank_accounts()
            .unwrap()
            .iter()
            .all(|card| card.shared_ledger)
    );
}

#[test]
fn an_inactive_account_takes_no_rows_and_can_still_be_read() {
    let (_dir, book) = new_book();
    statement(&book, 5, 100);
    book.set_bank_account_active(ACCOUNT, false).unwrap();

    assert!(matches!(
        book.add_statement_row(ACCOUNT, &row(6, 100)),
        Err(StoreError::Bank(BankError::Inactive))
    ));
    assert!(matches!(
        book.import_statement(ACCOUNT, "a.csv", "date,amount\n2026-03-06,1", "dana"),
        Err(StoreError::Bank(BankError::Inactive))
    ));
    assert_eq!(book.bank_page(ACCOUNT, date(1), date(31)).unwrap().len(), 1);
}

#[test]
fn unmatching_in_a_closed_month_needs_a_reason() {
    let (_dir, book) = new_book();
    let line = bank_line(receive(&book, 1, 5, 100));
    let paid = statement(&book, 5, 100);
    let id = book
        .match_bank_line(ACCOUNT, line, paid, 0, "dana")
        .unwrap();
    book.close_month(date(5)).unwrap();

    assert!(matches!(
        book.unmatch_bank_line(id, "dana", "  "),
        Err(StoreError::Recon(ReconError::ReasonRequired))
    ));
    book.unmatch_bank_line(id, "dana", "שורה אחרת").unwrap();

    assert_eq!(book.bank_match_audit_log().unwrap()[1].reason, "שורה אחרת");
}

#[test]
fn repeated_lines_are_counted_and_a_file_adds_only_new_ones() {
    let (_dir, book) = new_book();
    let two = "date,amount,description\n2026-03-05,-5,עמלה\n2026-03-05,-5,עמלה";
    let three = format!("{two}\n2026-03-05,-5,עמלה");
    let import = |csv: &str| {
        let report = book
            .import_statement(ACCOUNT, "page.csv", csv, "dana")
            .unwrap();
        (report.inserted, report.existing)
    };

    assert_eq!(import(two), (2, 0));
    assert_eq!(import(two), (0, 2));
    assert_eq!(import(&three), (1, 2));

    let intakes: i64 = book
        .connection()
        .query_row("SELECT COUNT(*) FROM bank_intake", [], |row| row.get(0))
        .unwrap();
    assert_eq!(intakes, 2);
    assert_eq!(book.bank_page(ACCOUNT, date(1), date(31)).unwrap().len(), 3);
}

#[test]
fn rows_are_found_by_account_and_text() {
    let (_dir, book) = new_book();
    statement(&book, 5, 100);
    statement(&book, 6, -250);
    let month = Period::new(date(1), date(31)).unwrap();
    let filter = TextFilter {
        amount: Some(250),
        ..TextFilter::default()
    };

    let found = book.find_bank_rows(month, None, None, &filter).unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0, found[0].1.debit), (ACCOUNT, 250));
    assert!(matches!(
        book.find_bank_rows(month, Some(SECOND), None, &filter),
        Err(StoreError::Deposit(DepositError::UnknownBankAccount))
    ));
}

#[test]
fn a_cancelled_entry_and_its_storno_are_not_open() {
    let (_dir, book) = new_book();
    let wrong = receive(&book, 1, 5, 100);
    let signed = Signature {
        user: "dana",
        reason: "טעות",
    };
    let storno = book.reverse(wrong, date(8), signed).unwrap();
    let open = |day| -> Vec<BookLineId> {
        let report = book.bank_reconciliation(ACCOUNT, date(day)).unwrap();
        report.unmatched_book.iter().map(|line| line.id).collect()
    };

    assert_eq!(open(7), [bank_line(wrong)]);
    assert_eq!(open(31), []);
    assert!(
        book.bank_reconciliation(ACCOUNT, date(31))
            .unwrap()
            .reconciled()
    );

    // The bank did see the money, so the storno stays open against the matched original.
    let paid = statement(&book, 5, 100);
    book.match_bank_line(ACCOUNT, bank_line(wrong), paid, 0, "dana")
        .unwrap();
    assert_eq!(open(31), [bank_line(storno)]);
}

#[test]
fn a_zero_difference_leaves_open_lines_open_until_matched() {
    let (_dir, book) = new_book();
    let line = bank_line(receive(&book, 1, 5, 100));
    let paid = statement(&book, 5, 100);

    let before = book.bank_reconciliation(ACCOUNT, date(31)).unwrap();
    assert_eq!(before.difference(), Ok(0));
    assert_eq!(
        (
            before.unmatched_book.len(),
            before.unmatched_statement.len()
        ),
        (1, 1)
    );
    assert!(!before.reconciled());

    book.match_bank_line(ACCOUNT, line, paid, 0, "dana")
        .unwrap();
    assert!(
        book.bank_reconciliation(ACCOUNT, date(31))
            .unwrap()
            .reconciled()
    );
}

#[test]
fn an_opening_balance_of_the_statement_leaves_nothing_unexplained() {
    let (_dir, book) = new_book();
    book.connection()
        .execute(
            "INSERT INTO opening_balance (year, account, side, amount) VALUES (2026, ?1, 'debit', 500000)",
            [BANK],
        )
        .unwrap();
    book.connection()
        .execute(
            "INSERT INTO opening_balance (year, account, side, amount) VALUES (2026, ?1, 'credit', 500000)",
            [SALES],
        )
        .unwrap();
    let report = || book.bank_reconciliation(ACCOUNT, date(31)).unwrap();
    assert_eq!(report().unexplained(), Ok(500_000));

    let opening = BankOpening {
        balance: 500_000,
        date: date(2),
    };
    book.set_bank_opening(ACCOUNT, Some(opening)).unwrap();
    // A row before the opening date is already part of the balance.
    statement(&book, 1, 700);

    assert_eq!(report().statement_balance, 500_000);
    assert_eq!(report().unexplained(), Ok(0));
    assert!(report().reconciled());
    assert_eq!(book.list_bank_accounts().unwrap()[0].opening, Some(opening));
}

#[test]
fn a_book_of_the_previous_version_upgrades_and_loses_its_orphan_matches() {
    let (dir, book) = new_book();
    let kept = bank_line(receive(&book, 1, 5, 100));
    let paid = statement(&book, 5, 100);
    let lost = statement(&book, 6, 200);
    book.match_bank_line(ACCOUNT, kept, paid, 0, "dana")
        .unwrap();
    book.connection()
        .execute_batch(&format!(
            "INSERT INTO bank_match (statement_row, entry_id, line_no, matched_at, matched_by) \
             VALUES ({lost}, 999, 1, '2026-03-06', 'dana'); \
             UPDATE bank_statement_row SET matched = 1 WHERE id = {lost}; \
             ALTER TABLE bank_statement_row DROP COLUMN intake_id; \
             DROP TABLE bank_intake; \
             ALTER TABLE bank_account DROP COLUMN opening_balance; \
             ALTER TABLE bank_account DROP COLUMN opening_date; \
             ALTER TABLE bank_match_audit DROP COLUMN reason; \
             ALTER TABLE bank_match_audit DROP COLUMN window_days; \
             ALTER TABLE journal_line DROP COLUMN value_date; \
             ALTER TABLE journal_line DROP COLUMN second_reference; \
             ALTER TABLE journal_line DROP COLUMN sort_code; \
             DELETE FROM schema_version WHERE version >= 53;"
        ))
        .unwrap();
    assert_eq!(book.schema_version().unwrap(), 52);
    drop(book);

    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let book = db.open_book(&number()).unwrap();

    assert_eq!(book.schema_version().unwrap(), 56);
    assert_eq!(book.bank_matches().unwrap().len(), 1);
    let cleanup = book.bank_match_audit_log().unwrap().pop().unwrap();
    assert_eq!(
        (
            cleanup.action.as_str(),
            cleanup.statement_row,
            cleanup.book_line.as_str()
        ),
        ("unmatch", lost, "j999.1")
    );
    assert!(!cleanup.reason.is_empty());
    let page = book.bank_page(ACCOUNT, date(1), date(31)).unwrap();
    assert_eq!(
        page.iter().map(|row| row.matched).collect::<Vec<_>>(),
        [true, false]
    );
}
