use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::{BookLineId, ReconError};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::Period;
use auden_store::{BankAccount, BookDb, BusinessDb, NewBankGroup, Signature, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BANK: u32 = 120;
const SALES: u32 = 700;
const FEES: u32 = 800;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};
const BY: Signature<'static> = Signature {
    user: "dana",
    reason: "הפקדה מרוכזת",
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [
        (BANK, AccountType::Asset),
        (SALES, AccountType::Income),
        (FEES, AccountType::Expense),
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
    let entry = book
        .post_entry(&JournalEntry {
            date: date(day),
            reference: "הפקדה".to_owned(),
            number,
            description: String::new(),
            status: EntryStatus::Open,
            lines: vec![line(BANK, Side::Debit), line(SALES, Side::Credit)],
        })
        .unwrap()
        .id;
    BookLineId::Journal { entry, line: 1 }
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

fn group(lines: &[BookLineId], rows: &[i64], fee: Option<u32>) -> NewBankGroup {
    NewBankGroup {
        account: ACCOUNT,
        book_lines: lines.to_vec(),
        statement_rows: rows.to_vec(),
        fee_account: fee,
        window: 3,
    }
}

fn assert_reconciled(book: &BookDb) {
    let report = book.bank_reconciliation(ACCOUNT, date(31)).unwrap();
    assert!(report.reconciled(), "{report:?}");
}

fn open_counts(book: &BookDb, to: u32) -> (usize, usize) {
    let report = book.bank_reconciliation(ACCOUNT, date(to)).unwrap();
    assert_eq!(report.unexplained(), Ok(0));
    (
        report.unmatched_book.len(),
        report.unmatched_statement.len(),
    )
}

fn balance(book: &BookDb, account: u32) -> i64 {
    book.ledger(account, Period::new(date(1), date(31)).unwrap())
        .unwrap()
        .closing
}

#[test]
fn one_statement_row_settles_three_book_lines_until_undone() {
    let (_dir, book) = new_book();
    let lines = [
        receive(&book, 1, 5, 100),
        receive(&book, 2, 5, 200),
        receive(&book, 3, 6, 300),
    ];
    let row = statement(&book, 6, 600);

    let id = book
        .match_bank_group(&group(&lines, &[row], None), BY)
        .unwrap();

    assert_reconciled(&book);
    assert!(book.bank_proposals(ACCOUNT, 3).unwrap().is_empty());
    assert!(book.bank_page(ACCOUNT, date(1), date(31)).unwrap()[0].matched);
    assert_eq!(open_counts(&book, 5), (2, 0));
    assert_eq!(book.bank_groups().unwrap()[0].book_lines.len(), 3);

    book.undo_bank_group(id, BY).unwrap();

    assert!(book.bank_groups().unwrap().is_empty());
    assert_eq!(open_counts(&book, 31), (3, 1));
}

#[test]
fn three_statement_rows_settle_one_book_line_until_undone() {
    let (_dir, book) = new_book();
    let line = receive(&book, 1, 5, 600);
    let rows = [
        statement(&book, 5, 100),
        statement(&book, 6, 200),
        statement(&book, 7, 300),
    ];

    let id = book
        .match_bank_group(&group(&[line], &rows, None), BY)
        .unwrap();

    assert_reconciled(&book);
    // A report between the rows shows the whole group open and still adds up.
    assert_eq!(open_counts(&book, 6), (1, 2));

    book.undo_bank_group(id, BY).unwrap();

    assert_eq!(open_counts(&book, 31), (1, 3));
}

#[test]
fn a_fee_difference_posts_a_fee_entry_that_undo_reverses() {
    let (_dir, book) = new_book();
    let line = receive(&book, 1, 5, 1_000);
    let row = statement(&book, 6, 970);
    assert!(matches!(
        book.match_bank_group(&group(&[line], &[row], None), BY),
        Err(StoreError::Recon(ReconError::GroupShape))
    ));

    let id = book
        .match_bank_group(&group(&[line], &[row], Some(FEES)), BY)
        .unwrap();

    assert_reconciled(&book);
    assert_eq!(balance(&book, FEES), 30);
    let fee = book.bank_groups().unwrap()[0].fee_entry.unwrap();
    assert!(book.delete_entry_draft(fee, "x").is_err());

    book.undo_bank_group(id, BY).unwrap();

    assert_eq!(balance(&book, FEES), 0);
    assert_eq!(open_counts(&book, 31), (1, 1));
}

#[test]
fn a_line_or_a_row_is_never_in_two_matches() {
    let (_dir, book) = new_book();
    let first = receive(&book, 1, 5, 100);
    let second = receive(&book, 2, 5, 200);
    let single = receive(&book, 3, 5, 50);
    let row = statement(&book, 5, 300);
    let alone = statement(&book, 5, 50);
    let free = statement(&book, 5, 100);
    book.match_bank_line(ACCOUNT, single, alone, 0, "dana")
        .unwrap();
    book.match_bank_group(&group(&[first, second], &[row], None), BY)
        .unwrap();

    for (lines, rows, fee) in [
        (vec![single, first], vec![free], None),
        (vec![first], vec![free], Some(FEES)),
        (vec![single], vec![free], Some(FEES)),
    ] {
        assert!(matches!(
            book.match_bank_group(&group(&lines, &rows, fee), BY),
            Err(StoreError::Recon(ReconError::BookLineMatched(_)))
        ));
    }
    let open = receive(&book, 4, 5, 300);
    for taken in [row, alone] {
        assert!(matches!(
            book.match_bank_group(&group(&[open], &[taken, free], None), BY),
            Err(StoreError::Recon(ReconError::StatementLineMatched(_)))
        ));
    }
    assert!(matches!(
        book.match_bank_line(ACCOUNT, first, free, 0, "dana"),
        Err(StoreError::Recon(ReconError::BookLineMatched(_)))
    ));
    // The database refuses it too.
    assert!(
        book.connection()
            .execute(
                "INSERT INTO bank_match (statement_row, cash_row, entry_id, line_no, matched_at, \
                 matched_by) VALUES (?1, NULL, 999, 1, 'now', 'dana')",
                [row],
            )
            .is_err()
    );
}

#[test]
fn a_closed_month_refuses_saving_and_undoing() {
    let (_dir, book) = new_book();
    let lines = [receive(&book, 1, 5, 100), receive(&book, 2, 5, 200)];
    let row = statement(&book, 5, 300);
    book.close_month(date(1)).unwrap();

    assert!(matches!(
        book.match_bank_group(&group(&lines, &[row], None), BY),
        Err(StoreError::ClosedMonth(_))
    ));

    book.reopen_month(date(1), "dana", "תיקון").unwrap();
    let id = book
        .match_bank_group(&group(&lines, &[row], None), BY)
        .unwrap();
    book.close_month(date(1)).unwrap();

    assert!(matches!(
        book.undo_bank_group(id, BY),
        Err(StoreError::ClosedMonth(_))
    ));
    assert_eq!(book.bank_groups().unwrap().len(), 1);
}
