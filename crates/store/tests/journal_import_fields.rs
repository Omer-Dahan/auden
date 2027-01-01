use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{BookDb, BusinessDb, Signature};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 110;
const INCOME: u32 = 800;

fn number() -> BusinessNumber {
    "514000009".parse().unwrap()
}

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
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
    for (code, kind) in [(CASH, AccountType::Asset), (INCOME, AccountType::Income)] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code: None,
            report_section: String::new(),
            vat_code: None,
        })
        .unwrap();
    }
    (dir, book)
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn entry(lines: Vec<JournalLine>) -> JournalEntry {
    JournalEntry {
        date: date(1),
        reference: "77".to_owned(),
        number: 1,
        description: String::new(),
        status: EntryStatus::Open,
        lines,
    }
}

fn plain(account: u32, side: Side) -> JournalLine {
    JournalLine {
        account,
        side,
        amount: 10_000,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }
}

fn imported() -> JournalEntry {
    let cash = JournalLine {
        value_date: Some(date(4)),
        second_reference: Some("R-300".to_owned()),
        sort_code: Some(55),
        ..plain(CASH, Side::Debit)
    };
    entry(vec![cash, plain(INCOME, Side::Credit)])
}

#[test]
fn a_version_55_book_keeps_its_lines_with_the_fields_empty() {
    let (dir, book) = new_book();
    let stored = entry(vec![plain(CASH, Side::Debit), plain(INCOME, Side::Credit)]);
    let id = book.post_entry(&stored).unwrap().id;
    book.connection()
        .execute_batch(
            "ALTER TABLE journal_line DROP COLUMN value_date; \
             ALTER TABLE journal_line DROP COLUMN second_reference; \
             ALTER TABLE journal_line DROP COLUMN sort_code; \
             DELETE FROM schema_version WHERE version >= 56;",
        )
        .unwrap();
    assert_eq!(book.schema_version().unwrap(), 55);
    drop(book);

    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let book = db.open_book(&number()).unwrap();

    assert_eq!(book.schema_version().unwrap(), 56);
    assert_eq!(book.entry_detail(id).unwrap().entry, stored);
}

#[test]
fn the_imported_fields_are_read_back_and_a_reversal_copies_them() {
    let (_dir, book) = new_book();
    let stored = imported();
    let id = book.post_entry(&stored).unwrap().id;
    assert_eq!(book.entry_detail(id).unwrap().entry, stored);

    let by = Signature {
        user: "דנה",
        reason: "טעות",
    };
    let storno = book.reverse(id, date(9), by).unwrap();

    let reversed = book.entry_detail(storno).unwrap().entry.lines;
    let expected: Vec<_> = stored
        .lines
        .into_iter()
        .map(|line| JournalLine {
            side: match line.side {
                Side::Debit => Side::Credit,
                Side::Credit => Side::Debit,
            },
            ..line
        })
        .collect();
    assert_eq!(reversed, expected);
}
