use std::path::Path;
use std::process::{Command, Output};

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{
    EntryStatus, JournalEntry, JournalError, JournalLine, Totals, account_totals,
};
use auden_core::money::parse_agorot;
use auden_store::{BookDb, BusinessDb, PostOutcome, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const CASH: u32 = 1000;
const SALES: u32 = 4000;
const VAT: u32 = 2000;

fn new_book() -> (TempDir, BookDb) {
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
        (VAT, "מע\"מ עסקאות", AccountType::Liability),
        (SALES, "מכירות", AccountType::Income),
    ] {
        book.add_account(&account(code, name, kind)).unwrap();
    }
    (dir, book)
}

fn account(code: u32, name: &str, kind: AccountType) -> Account {
    Account {
        code,
        name: name.to_owned(),
        side: kind.normal_side(),
        kind,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    }
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn line(account: u32, side: Side, amount: i64) -> JournalLine {
    JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }
}

fn sale(reference: &str, net: i64, vat: i64) -> JournalEntry {
    JournalEntry {
        date: day(10),
        reference: reference.to_owned(),
        number: 1,
        description: "מכירה במזומן".to_owned(),
        status: EntryStatus::Open,
        lines: vec![
            line(CASH, Side::Debit, net + vat),
            line(SALES, Side::Credit, net),
            line(VAT, Side::Credit, vat),
        ],
    }
}

fn march(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(day(1), day(31)).unwrap()
}

#[test]
fn rejects_an_unbalanced_entry() {
    let (_dir, book) = new_book();
    let mut entry = sale("100", 10_000, 1_800);
    entry.lines[0].amount -= 1;

    let err = book.post_entry(&entry).unwrap_err();

    assert!(matches!(
        err,
        StoreError::Journal(JournalError::Unbalanced {
            debit: 11_799,
            credit: 11_800
        })
    ));
    assert_eq!(
        err.to_string(),
        "הפקודה אינה מאוזנת: חובה 117.99, זכות 118.00"
    );
    assert!(march(&book).is_empty());
}

#[test]
fn rejects_malformed_entries() {
    let valid = sale("100", 10_000, 1_800);
    let with_lines = |lines| JournalEntry {
        lines,
        ..valid.clone()
    };

    assert_eq!(
        with_lines(vec![line(CASH, Side::Debit, 5)]).validate(),
        Err(JournalError::TooFewLines)
    );
    for amount in [0, -5] {
        let lines = vec![
            line(CASH, Side::Debit, amount),
            line(SALES, Side::Credit, amount),
        ];
        assert_eq!(
            with_lines(lines).validate(),
            Err(JournalError::NonPositiveAmount)
        );
    }
    assert_eq!(
        with_lines(vec![line(CASH, Side::Debit, i64::MAX); 2]).validate(),
        Err(JournalError::TooLarge)
    );
    let blank = JournalEntry {
        reference: " ".to_owned(),
        ..valid.clone()
    };
    assert_eq!(blank.validate(), Err(JournalError::EmptyReference));
}

#[test]
fn posts_a_balanced_entry_once() {
    let (_dir, book) = new_book();
    let entry = sale("100", 10_000, 1_800);

    let first = book.post_entry(&entry).unwrap();
    assert_eq!(first.outcome, PostOutcome::Created);
    assert_eq!(march(&book), std::slice::from_ref(&entry));

    let mut reordered = entry.clone();
    reordered.lines.reverse();
    let again = book.post_entry(&reordered).unwrap();
    assert_eq!(
        (again.id, again.outcome),
        (first.id, PostOutcome::Unchanged)
    );

    assert!(matches!(
        book.post_entry(&sale("100", 20_000, 3_600)),
        Err(StoreError::EntryConflict { number: 1, .. })
    ));
    let second = JournalEntry { number: 2, ..entry };
    assert_eq!(
        book.post_entry(&second).unwrap().outcome,
        PostOutcome::Created
    );
    assert_eq!(march(&book).len(), 2);
}

#[test]
fn opens_a_draft_when_posted_again() {
    let (_dir, book) = new_book();
    let open = sale("100", 10_000, 1_800);
    let draft = JournalEntry {
        status: EntryStatus::Draft,
        ..open.clone()
    };
    book.post_entry(&draft).unwrap();
    assert!(account_totals(&march(&book)).unwrap().is_empty());

    assert_eq!(book.post_entry(&open).unwrap().outcome, PostOutcome::Opened);
    assert_eq!(
        book.post_entry(&draft).unwrap().outcome,
        PostOutcome::Unchanged
    );
    assert_eq!(march(&book), [open]);
}

#[test]
fn refuses_an_unknown_account_and_stores_nothing() {
    let (_dir, book) = new_book();
    let mut entry = sale("100", 10_000, 1_800);
    entry.lines[2].account = 9999;

    assert!(matches!(
        book.post_entry(&entry),
        Err(StoreError::AccountNotFound(9999))
    ));
    assert!(march(&book).is_empty());
    assert!(matches!(
        book.add_account(&account(CASH, "בנק", AccountType::Asset)),
        Err(StoreError::DuplicateAccount(CASH))
    ));
}

#[test]
fn account_sums_equal_the_line_sums() {
    let (_dir, book) = new_book();
    book.post_entry(&sale("100", 10_000, 1_800)).unwrap();
    book.post_entry(&sale("101", 2_550, 459)).unwrap();

    let entries = march(&book);
    let totals = account_totals(&entries).unwrap();

    let debit = |debit| Totals { debit, credit: 0 };
    let credit = |credit| Totals { debit: 0, credit };
    assert_eq!(totals[&CASH], debit(14_809));
    assert_eq!(totals[&SALES], credit(12_550));
    assert_eq!(totals[&VAT], credit(2_259));
    let line_sum: i64 = entries
        .iter()
        .flat_map(|e| &e.lines)
        .map(|l| l.amount)
        .sum();
    let account_sum: i64 = totals.values().map(|t| t.debit + t.credit).sum();
    assert_eq!(account_sum, line_sum);
}

#[test]
fn parses_amounts_into_agorot() {
    assert_eq!(parse_agorot("118"), Ok(11_800));
    assert_eq!(parse_agorot("0.5"), Ok(50));
    for text in [
        "",
        "-1",
        "1.",
        ".5",
        "1.234",
        "1,000",
        "99999999999999999999",
    ] {
        assert!(parse_agorot(text).is_err(), "{text}");
    }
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
fn command_line_adds_accounts_posts_and_lists() {
    let (dir, _book) = new_book();
    let run = |args: &[&str]| {
        let output = auden(dir.path(), args);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let post = |credit: &str| {
        auden(
            dir.path(),
            &[
                "journal",
                "post",
                "--date",
                "2026-03-10",
                "--ref",
                "200",
                "--debit",
                "1100:118",
                "--credit",
                credit,
            ],
        )
    };

    run(&[
        "account", "add", "--code", "1100", "--name", "בנק", "--type", "נכס",
    ]);
    assert!(run(&["account", "list"]).contains("1100 | בנק | נכס | חובה"));

    let rejected = post("4000:117");
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    let stderr = String::from_utf8(rejected.stderr).unwrap();
    assert!(stderr.contains("אינה מאוזנת"), "{stderr}");

    assert!(post("4000:118").status.success());
    let listed = run(&[
        "journal",
        "list",
        "--from",
        "2026-03-01",
        "--to",
        "2026-03-31",
    ]);
    assert!(
        listed.contains("לתקופה 2026-03-01 עד 2026-03-31"),
        "{listed}"
    );
    assert!(listed.contains("4000 | זכות 118.00"), "{listed}");
}
