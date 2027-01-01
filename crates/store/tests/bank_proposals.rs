use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::{BookLineId, ReconError};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine};
use auden_store::{BankAccount, BankProposal, BookDb, BusinessDb, Cell, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BANK: u32 = 120;
const SALES: u32 = 700;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn new_book() -> (TempDir, BookDb) {
    let number: BusinessNumber = "514000009".parse().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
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

fn receive(book: &BookDb, number: u32, day: NaiveDate, amount: i64) -> BookLineId {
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
            date: day,
            reference: "הפקדה ידנית".to_owned(),
            number,
            description: String::new(),
            status: EntryStatus::Open,
            lines: vec![line(BANK, Side::Debit), line(SALES, Side::Credit)],
        })
        .unwrap()
        .id;
    BookLineId::Journal { entry, line: 1 }
}

fn statement(book: &BookDb, day: NaiveDate, amount: i64, reference: &str) -> i64 {
    book.add_statement_row(
        ACCOUNT,
        &StatementEntry {
            value_date: day,
            amount,
            reference: reference.to_owned(),
            description: "עמלה".to_owned(),
        },
    )
    .unwrap()
}

fn entries(book: &BookDb) -> usize {
    book.list_entries(date(1, 1), date(12, 31)).unwrap().len()
}

#[test]
fn a_pair_is_proposed_only_when_neither_side_has_another_candidate() {
    let (_dir, book) = new_book();
    let single = receive(&book, 1, date(3, 5), 100);
    let paid = statement(&book, date(3, 6), 100, "");
    // Two rows as good as each other for one line, and two lines for one row.
    receive(&book, 2, date(3, 5), 200);
    statement(&book, date(3, 4), 200, "");
    statement(&book, date(3, 6), 200, "");
    receive(&book, 3, date(3, 5), 300);
    receive(&book, 4, date(3, 5), 300);
    statement(&book, date(3, 5), 300, "");

    assert_eq!(
        book.bank_proposals(ACCOUNT, 3).unwrap(),
        [BankProposal {
            book_line: single,
            statement_row: paid,
        }]
    );
}

#[test]
fn a_cheque_is_proposed_and_approved_by_its_due_date() {
    let (dir, book) = new_book();
    // A payment entry dated on the day the cheque was written, due two months later.
    let raw = rusqlite::Connection::open(dir.path().join("books/514000009.auden.db")).unwrap();
    raw.execute_batch(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO issued_cheque (id, bank, branch, number, payee, amount, due_date)
             VALUES (1, 12, 600, 55, 'ספק', 400, '2026-05-10');
         INSERT INTO supplier_payment (number, supplier, date, amount, cheque)
             VALUES (1, 1, '2026-03-01', 400, 1);
         INSERT INTO journal_entry (id, date, reference, number, description, status)
             VALUES (90, '2026-03-01', 'תשלום לספק', 1, '', 'open');
         INSERT INTO journal_line (entry_id, line_no, account, side, amount)
             VALUES (90, 1, 700, 'debit', 400), (90, 2, 120, 'credit', 400);",
    )
    .unwrap();
    let line = BookLineId::Journal { entry: 90, line: 2 };
    let cashed = statement(&book, date(5, 11), -400, "55");

    let proposals = book.bank_proposals(ACCOUNT, 3).unwrap();
    assert_eq!(
        proposals,
        [BankProposal {
            book_line: line,
            statement_row: cashed,
        }]
    );
    book.match_bank_line(ACCOUNT, line, cashed, 3, "dana")
        .unwrap();
}

#[test]
fn an_entry_from_a_row_is_prefilled_saved_and_matched() {
    let (_dir, book) = new_book();
    let fee = statement(&book, date(3, 9), -250, "");

    let entry = book.bank_row_entry(ACCOUNT, fee, SALES).unwrap();
    assert_eq!(entry.date, date(3, 9));
    assert_eq!((entry.reference.as_str(), entry.number), ("בנק", 1));
    assert_eq!(entry.description, "עמלה");
    assert_eq!(
        entry
            .lines
            .iter()
            .map(|line| (line.account, line.side, line.amount))
            .collect::<Vec<_>>(),
        [(BANK, Side::Credit, 250), (SALES, Side::Debit, 250)]
    );

    let saved = book
        .post_bank_entry(ACCOUNT, fee, &entry, 3, "dana")
        .unwrap();
    assert_eq!(book.bank_matches().unwrap()[0].id, saved.match_id);
    assert!(
        book.bank_reconciliation(ACCOUNT, date(3, 31))
            .unwrap()
            .reconciled()
    );
    let next = statement(&book, date(3, 10), -250, "");
    assert_eq!(book.bank_row_entry(ACCOUNT, next, SALES).unwrap().number, 2);
}

#[test]
fn a_second_approval_is_refused() {
    let (_dir, book) = new_book();
    let line = receive(&book, 1, date(3, 5), 100);
    let paid = statement(&book, date(3, 5), 100, "");
    let other = statement(&book, date(3, 9), 900, "778");
    let entry = book.bank_row_entry(ACCOUNT, other, SALES).unwrap();

    book.match_bank_line(ACCOUNT, line, paid, 3, "dana")
        .unwrap();
    assert!(matches!(
        book.match_bank_line(ACCOUNT, line, paid, 3, "dana"),
        Err(StoreError::Recon(ReconError::BookLineMatched(_)))
    ));
    book.post_bank_entry(ACCOUNT, other, &entry, 3, "dana")
        .unwrap();
    assert!(matches!(
        book.post_bank_entry(ACCOUNT, other, &entry, 3, "dana"),
        Err(StoreError::Recon(ReconError::StatementLineMatched(_)))
    ));
    assert_eq!(entries(&book), 2);
    assert!(book.bank_proposals(ACCOUNT, 3).unwrap().is_empty());
}

#[test]
fn an_unbalanced_entry_or_another_amount_saves_nothing() {
    let (_dir, book) = new_book();
    let row = statement(&book, date(3, 5), 100, "");
    let mut entry = book.bank_row_entry(ACCOUNT, row, SALES).unwrap();
    entry.lines[1].amount = 90;
    assert!(matches!(
        book.post_bank_entry(ACCOUNT, row, &entry, 3, "dana"),
        Err(StoreError::Journal(JournalError::Unbalanced { .. }))
    ));
    entry.lines[0].amount = 90;
    assert!(matches!(
        book.post_bank_entry(ACCOUNT, row, &entry, 3, "dana"),
        Err(StoreError::Recon(ReconError::AmountMismatch))
    ));
    assert_eq!(entries(&book), 0);
    assert!(book.bank_matches().unwrap().is_empty());
}

#[test]
fn a_closed_month_saves_neither_an_entry_nor_a_match() {
    let (_dir, book) = new_book();
    let line = receive(&book, 1, date(3, 31), 100);
    let april = statement(&book, date(4, 1), 100, "");
    let march = statement(&book, date(3, 30), 500, "");
    let late = statement(&book, date(4, 2), 700, "");
    book.close_month(date(3, 1)).unwrap();

    assert!(book.bank_proposals(ACCOUNT, 3).unwrap().is_empty());
    assert!(matches!(
        book.match_bank_line(ACCOUNT, line, april, 3, "dana"),
        Err(StoreError::ClosedMonth(_))
    ));
    let entry = book.bank_row_entry(ACCOUNT, march, SALES).unwrap();
    assert!(matches!(
        book.post_bank_entry(ACCOUNT, march, &entry, 3, "dana"),
        Err(StoreError::ClosedMonth(_))
    ));
    let mut backdated = book.bank_row_entry(ACCOUNT, late, SALES).unwrap();
    backdated.date = date(3, 31);
    assert!(matches!(
        book.post_bank_entry(ACCOUNT, late, &backdated, 3, "dana"),
        Err(StoreError::ClosedMonth(_))
    ));
    assert_eq!(entries(&book), 1);
    assert!(book.bank_matches().unwrap().is_empty());
}

#[test]
fn the_table_lists_the_open_lines_and_the_balances() {
    let (_dir, book) = new_book();
    receive(&book, 1, date(3, 5), 100);
    statement(&book, date(3, 20), 70, "9");

    let table = book.bank_recon_table(ACCOUNT, date(3, 31)).unwrap();

    let amounts: Vec<_> = table
        .rows
        .iter()
        .map(|row| (row.summary, row.cells[5].clone()))
        .collect();
    assert_eq!(
        amounts,
        [
            (false, Cell::Money(100)),
            (false, Cell::Money(70)),
            (true, Cell::Money(100)),
            (true, Cell::Money(70)),
            (true, Cell::Money(30)),
            (true, Cell::Money(0)),
        ]
    );
    assert!(!table.empty);
}
