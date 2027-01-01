use std::collections::BTreeMap;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{BookDb, BusinessDb, EditError, EntryEdit, Signature, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 110;
const INCOME: u32 = 800;
const CAPITAL: u32 = 900;

fn new_book() -> (TempDir, BookDb) {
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
    for (code, kind) in [
        (CASH, AccountType::Asset),
        (INCOME, AccountType::Income),
        (CAPITAL, AccountType::Equity),
    ] {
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

fn post(book: &BookDb, year: i32, number: u32, status: EntryStatus) -> i64 {
    let line = |account, side| JournalLine {
        account,
        side,
        amount: 10_000,
        project: None,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    book.post_entry(&JournalEntry {
        date: NaiveDate::from_ymd_opt(year, 3, 1).unwrap(),
        reference: "77".to_owned(),
        number,
        description: String::new(),
        status,
        lines: vec![line(CASH, Side::Debit), line(INCOME, Side::Credit)],
    })
    .unwrap()
    .id
}

fn seen(book: &BookDb) -> usize {
    book.security_audit_log().unwrap().len()
}

fn audit_after(book: &BookDb, seen: usize) -> usize {
    book.security_audit_log().unwrap().len() - seen
}

const BY: Signature<'static> = Signature {
    user: "דנה",
    reason: "טעות בסכום",
};

fn date(year: i32, month: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, 1).unwrap()
}

/// Debit less credit of every account that any entry touched.
fn balances(book: &BookDb) -> BTreeMap<u32, i64> {
    let mut balances = BTreeMap::new();
    for entry in book.list_entries(date(2000, 1), date(2100, 1)).unwrap() {
        for line in entry.lines {
            let sign = if line.side == Side::Debit { 1 } else { -1 };
            *balances.entry(line.account).or_insert(0) += sign * line.amount;
        }
    }
    balances
}

fn zeroed() -> BTreeMap<u32, i64> {
    BTreeMap::from([(CASH, 0), (INCOME, 0)])
}

#[test]
fn a_storno_brings_every_account_of_the_entry_back_to_zero() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);

    let storno = book.reverse(id, date(2026, 4), BY).unwrap();

    assert_eq!(balances(&book), zeroed());
    let entry = book.entry_detail(storno).unwrap().entry;
    assert_eq!((entry.reference.as_str(), entry.number), ("77", 2));
    assert_eq!(entry.status, EntryStatus::Open);
    assert_eq!(entry.date, date(2026, 4));
    let log = book.edit_audit_log().unwrap();
    assert_eq!(
        (log[0].entity_id, log[0].field.as_str(), log[0].new.as_str()),
        (id, "storno", storno.to_string().as_str())
    );
}

#[test]
fn a_second_storno_and_a_storno_of_a_storno_or_a_draft_are_refused() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);
    let draft = post(&book, 2026, 9, EntryStatus::Draft);
    let storno = book.reverse(id, date(2026, 4), BY).unwrap();
    let start = seen(&book);

    assert!(matches!(
        book.reverse(id, date(2026, 5), BY),
        Err(StoreError::Edit(EditError::AlreadyReversed(..)))
    ));
    assert!(matches!(
        book.reverse(storno, date(2026, 5), BY),
        Err(StoreError::Edit(EditError::StornoOfStorno(_)))
    ));
    assert!(matches!(
        book.reverse(draft, date(2026, 5), BY),
        Err(StoreError::Edit(EditError::DraftStorno(_)))
    ));
    assert_eq!(audit_after(&book, start), 0);
}

#[test]
fn a_source_in_a_closed_year_is_reversed_in_an_open_date() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);
    book.close_year(2026, CAPITAL).unwrap();
    let before = balances(&book);

    assert!(matches!(
        book.reverse(id, date(2026, 12), BY),
        Err(StoreError::ClosedPeriod)
    ));
    assert_eq!(balances(&book), before);
    book.reverse(id, date(2027, 1), BY).unwrap();

    assert_eq!(balances(&book)[&CASH], 0);
}

#[test]
fn a_correction_reverses_and_posts_the_new_entry_together() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);
    let mut lines = book.entry_detail(id).unwrap().entry.lines;
    for line in &mut lines {
        line.amount = 7_000;
    }
    let edit = EntryEdit {
        lines: Some(lines),
        ..EntryEdit::default()
    };

    assert!(matches!(
        book.correct(id, date(2026, 4), &EntryEdit::default(), BY),
        Err(StoreError::Edit(EditError::NothingToCorrect))
    ));
    let done = book.correct(id, date(2026, 4), &edit, BY).unwrap();

    let new = book.entry_detail(done.correction).unwrap().entry;
    assert_eq!((new.number, new.date), (3, date(2026, 3)));
    assert_eq!(balances(&book)[&CASH], 7_000);
    assert!(book.reverse(id, date(2026, 5), BY).is_err());
}

#[test]
fn a_final_entry_takes_only_a_new_description() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);
    let moved = EntryEdit {
        date: Some(date(2026, 5)),
        ..EntryEdit::default()
    };
    let renamed = EntryEdit {
        description: Some("שכר דירה".to_owned()),
        ..EntryEdit::default()
    };

    assert!(matches!(
        book.edit_entry("77", 1, &moved, BY),
        Err(StoreError::Edit(EditError::FinalEntry(refused))) if refused == id
    ));
    assert_eq!(book.edit_entry("77", 1, &renamed, BY).unwrap(), 1);
}
