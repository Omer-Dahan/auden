use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::opening::OpeningError;
use auden_store::{BookDb, BusinessDb, EditError, StoreError};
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

fn status(book: &BookDb, id: i64) -> EntryStatus {
    book.entry_detail(id).unwrap().entry.status
}

/// Actions and subjects of the audit rows written after the first `seen`.
fn audit_after(book: &BookDb, seen: usize) -> Vec<(String, String)> {
    book.security_audit_log()
        .unwrap()
        .into_iter()
        .skip(seen)
        .map(|row| (row.action, row.subject))
        .collect()
}

fn seen(book: &BookDb) -> usize {
    book.security_audit_log().unwrap().len()
}

fn row(action: &str, subject: &str) -> (String, String) {
    (action.to_owned(), subject.to_owned())
}

#[test]
fn deleting_a_draft_removes_it_and_writes_one_audit_row() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Draft);
    let start = seen(&book);

    assert!(matches!(
        book.delete_entry_draft(id, "  "),
        Err(StoreError::Edit(EditError::EmptyReason))
    ));
    book.delete_entry_draft(id, "נקלטה בטעות").unwrap();

    assert!(matches!(
        book.entry_detail(id),
        Err(StoreError::Edit(EditError::EntryIdNotFound(_)))
    ));
    assert_eq!(
        audit_after(&book, start),
        [row("journal-delete", "77 1 2026-03-01, נקלטה בטעות")]
    );
}

#[test]
fn deleting_a_final_entry_is_refused() {
    let (_dir, book) = new_book();
    let id = post(&book, 2026, 1, EntryStatus::Open);
    let start = seen(&book);

    assert!(matches!(
        book.delete_entry_draft(id, "נקלטה בטעות"),
        Err(StoreError::Edit(EditError::NotDraft(refused))) if refused == id
    ));

    assert_eq!(status(&book, id), EntryStatus::Open);
    assert!(audit_after(&book, start).is_empty());
}

#[test]
fn drafts_are_posted_alone_or_together_with_one_audit_row() {
    let (_dir, book) = new_book();
    let ids: Vec<_> = (1..=3)
        .map(|number| post(&book, 2026, number, EntryStatus::Draft))
        .collect();
    let start = seen(&book);

    assert_eq!(book.post_drafts(&ids[..1]).unwrap(), 1);
    assert_eq!(book.post_drafts(&[ids[1], ids[2], ids[1]]).unwrap(), 2);

    for id in ids {
        assert_eq!(status(&book, id), EntryStatus::Open);
    }
    assert_eq!(
        audit_after(&book, start),
        [
            row("journal-release", "77 1 2026-03-01"),
            row("journal-release", "77 2 2026-03-01; 77 3 2026-03-01"),
        ]
    );
}

#[test]
fn a_failure_in_one_draft_rolls_the_whole_bulk_back() {
    let (_dir, book) = new_book();
    let draft = post(&book, 2026, 1, EntryStatus::Draft);
    let posted = post(&book, 2026, 2, EntryStatus::Open);
    let start = seen(&book);

    for bad in [posted, posted + 100] {
        assert!(book.post_drafts(&[draft, bad]).is_err());
        assert_eq!(status(&book, draft), EntryStatus::Draft);
    }

    assert!(audit_after(&book, start).is_empty());
}

#[test]
fn closing_a_year_is_refused_while_a_draft_sits_inside_it() {
    let (_dir, book) = new_book();
    let draft = post(&book, 2026, 1, EntryStatus::Draft);
    // A draft of the next year does not hold this one open.
    post(&book, 2027, 2, EntryStatus::Draft);
    let start = seen(&book);

    let refused = book.close_year(2026, CAPITAL);
    assert!(matches!(
        refused,
        Err(StoreError::Opening(OpeningError::OpenDrafts { year: 2026, ids }))
            if ids == draft.to_string()
    ));
    assert!(audit_after(&book, start).is_empty());

    book.post_drafts(&[draft]).unwrap();
    let start = seen(&book);
    book.close_year(2026, CAPITAL).unwrap();

    assert_eq!(
        audit_after(&book, start),
        [row("year-close", "2026, profit account 900")]
    );
}
