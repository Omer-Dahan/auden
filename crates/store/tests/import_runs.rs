use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::BookLineId;
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::import::{ImportBatch, ImportOpening, ImportReceipt, Mapping, Row, Source};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::receipt::{Payment, PaymentMethod};
use auden_store::{BankAccount, BookDb, BusinessDb, ImportError, RowAction, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 100;
const INCOME: u32 = 800;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn empty_book() -> (TempDir, BookDb) {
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
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn row<T>(key: &str, value: T) -> Row<T> {
    Row {
        key: key.to_owned(),
        value,
    }
}

fn account(code: u32, kind: AccountType) -> Account {
    Account {
        code,
        name: format!("חשבון {code}"),
        side: kind.normal_side(),
        kind,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    }
}

fn entry(number: u32, debit: u32, credit: u32) -> JournalEntry {
    let line = |account, side| JournalLine {
        account,
        side,
        amount: 5_000,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: date(3, 1),
        reference: "יבוא".to_owned(),
        number,
        description: "תנועה".to_owned(),
        status: EntryStatus::Open,
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    }
}

fn batch() -> ImportBatch {
    ImportBatch {
        source: Source {
            system: "test".to_owned(),
            fingerprint: "v1".to_owned(),
        },
        accounts: vec![
            row("a100", account(CASH, AccountType::Asset)),
            row("a800", account(INCOME, AccountType::Income)),
        ],
        customers: vec![row(
            "c1",
            Customer {
                name: "לקוח".to_owned(),
                kind: CardKind::Customer,
                tax_id: None,
                address: String::new(),
                city: String::new(),
                contact: String::new(),
                phone: String::new(),
                email: String::new(),
                payment_days: 0,
                withholding: WithholdingRate::from_hundredths(0).unwrap(),
                active: true,
                vat_dealer: None,
            },
        )],
        openings: vec![row(
            "o1",
            ImportOpening {
                year: 2026,
                account: CASH,
                side: Side::Debit,
                amount: 100,
            },
        )],
        entries: vec![row("e1", entry(1, CASH, INCOME))],
        receipts: vec![row(
            "r7",
            ImportReceipt {
                number: 7,
                date: date(3, 2),
                customer: "c1".to_owned(),
                notes: String::new(),
                payments: vec![Payment {
                    method: PaymentMethod::Cash,
                    amount: 5_000,
                }],
            },
        )],
        ..ImportBatch::default()
    }
}

fn run(book: &BookDb, batch: &ImportBatch) -> Result<auden_store::ImportRun, StoreError> {
    let plan = book.preview_import(batch, &Mapping::default())?;
    book.run_import(batch, &Mapping::default(), &plan.token)
}

/// Accounts, cards, entries and receipts in the book.
fn size(book: &BookDb) -> (i64, i64, i64, i64) {
    book.connection()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM account), (SELECT COUNT(*) FROM customer), \
             (SELECT COUNT(*) FROM journal_entry), (SELECT COUNT(*) FROM receipt)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

#[test]
fn a_second_run_adds_nothing_and_a_changed_row_is_not_overwritten() {
    let (_dir, book) = empty_book();
    let mut batch = batch();
    let first = run(&book, &batch).unwrap();
    assert_eq!(first.plan.count(RowAction::Create), 6);
    let stored = size(&book);

    let second = run(&book, &batch).unwrap();
    assert_eq!(second.plan.count(RowAction::Skip), 6);
    assert_eq!(size(&book), stored);

    batch.accounts[0].value.name = "שם אחר".to_owned();
    let third = run(&book, &batch).unwrap();
    assert_eq!(third.plan.count(RowAction::Difference), 1);
    assert_eq!(book.list_accounts().unwrap()[0].name, "חשבון 100");
}

#[test]
fn an_existing_record_is_reported_as_a_suspected_duplicate() {
    let (_dir, book) = empty_book();
    book.add_account(&account(CASH, AccountType::Asset))
        .unwrap();
    let done = run(&book, &batch()).unwrap();
    assert_eq!(done.plan.count(RowAction::Duplicate), 1);
}

#[test]
fn a_blocking_issue_midway_leaves_the_book_unchanged() {
    let (_dir, book) = empty_book();
    let mut batch = batch();
    batch.entries.push(row("e2", entry(2, CASH, 999)));
    let before = size(&book);
    let plan = book.preview_import(&batch, &Mapping::default()).unwrap();
    assert_eq!(plan.count(RowAction::Blocked), 1);
    let err = book
        .run_import(&batch, &Mapping::default(), &plan.token)
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Import(ImportError::Blocked { .. })
    ));
    assert_eq!(size(&book), before);
}

#[test]
fn run_demands_a_fresh_token() {
    let (_dir, book) = empty_book();
    let mut batch = batch();
    let mapping = Mapping::default();
    let stale = |result: Result<_, StoreError>| {
        assert!(matches!(
            result,
            Err(StoreError::Import(ImportError::StalePlan))
        ));
    };
    stale(book.run_import(&batch, &mapping, ""));
    let token = book.preview_import(&batch, &mapping).unwrap().token;
    book.add_account(&account(500, AccountType::Expense))
        .unwrap();
    stale(book.run_import(&batch, &mapping, &token));
    let token = book.preview_import(&batch, &mapping).unwrap().token;
    batch.source.fingerprint = "v2".to_owned();
    stale(book.run_import(&batch, &mapping, &token));
}

#[test]
fn undo_reverts_a_clean_run() {
    let (_dir, book) = empty_book();
    let before = size(&book);
    let done = run(&book, &batch()).unwrap();
    book.undo_import(done.id).unwrap();
    assert_eq!(size(&book), before);
    assert!(matches!(
        book.undo_import(done.id),
        Err(StoreError::Import(ImportError::AlreadyUndone(_)))
    ));
    // The guards are back and the source can be imported again.
    let again = run(&book, &batch()).unwrap();
    assert_eq!(again.plan.count(RowAction::Create), 6);
    assert!(
        book.connection()
            .execute("DELETE FROM receipt", [])
            .is_err()
    );
}

#[test]
fn undo_is_refused_after_a_dependent_write() {
    let (_dir, book) = empty_book();
    let done = run(&book, &batch()).unwrap();
    book.post_entry(&entry(2, CASH, INCOME)).unwrap();
    let before = size(&book);
    assert!(matches!(
        book.undo_import(done.id),
        Err(StoreError::Import(ImportError::Dependent(_)))
    ));
    assert_eq!(size(&book), before);
}

#[test]
fn undo_is_refused_while_an_imported_line_is_matched_to_the_bank() {
    let (_dir, book) = empty_book();
    let bank = BankAccount {
        bank: 12,
        branch: 600,
        number: 123_456,
    };
    // The bank's ledger account predates the import, so only the match ties the two.
    let bank_ledger = 120;
    book.add_account(&account(bank_ledger, AccountType::Asset))
        .unwrap();
    book.open_bank_account(bank, bank_ledger, "").unwrap();
    let mut batch = batch();
    batch.entries = vec![row("e1", entry(1, bank_ledger, INCOME))];
    let done = run(&book, &batch).unwrap();
    let statement_row = book
        .add_statement_row(
            bank,
            &StatementEntry {
                value_date: date(3, 1),
                amount: 5_000,
                reference: String::new(),
                description: String::new(),
            },
        )
        .unwrap();
    let entry: i64 = book
        .connection()
        .query_row("SELECT id FROM journal_entry", [], |row| row.get(0))
        .unwrap();
    let line = BookLineId::Journal { entry, line: 1 };
    let matched = book
        .match_bank_line(bank, line, statement_row, 0, "dana")
        .unwrap();

    let before = size(&book);
    let refusal = book.undo_import(done.id).unwrap_err();
    assert!(matches!(
        refusal,
        StoreError::Import(ImportError::BankMatched(_))
    ));
    assert!(
        refusal
            .to_string()
            .contains(&format!("פקודה {entry} שורה 1"))
    );
    assert_eq!(size(&book), before);
    assert_eq!(book.bank_matches().unwrap().len(), 1);

    book.unmatch_bank_line(matched, "dana", "").unwrap();
    book.undo_import(done.id).unwrap();
    assert!(book.bank_matches().unwrap().is_empty());
    let report = book.bank_reconciliation(bank, date(12, 31)).unwrap();
    assert!(report.unmatched_book.is_empty());
    assert_eq!(report.unmatched_statement.len(), 1);
}
