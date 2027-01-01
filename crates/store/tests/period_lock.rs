use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::opening::OpeningError;
use auden_store::{BookDb, BusinessDb, EntryLock, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 1000;
const SALES: u32 = 4000;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn march() -> NaiveDate {
    date(2026, 3, 1)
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
    for (code, kind) in [(CASH, AccountType::Asset), (SALES, AccountType::Income)] {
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

fn post(book: &BookDb, reference: &str, on: NaiveDate) -> Result<i64, StoreError> {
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
    })?;
    let id = book.connection().query_row(
        "SELECT id FROM journal_entry WHERE reference = ?1",
        [reference],
        |row| row.get(0),
    )?;
    Ok(id)
}

fn run(book: &BookDb, sql: &str) -> Result<(), StoreError> {
    book.connection().execute(sql, [])?;
    Ok(())
}

#[test]
fn only_the_days_of_the_closed_month_are_locked() {
    let (_dir, book) = book();
    book.close_month(date(2026, 3, 17)).unwrap();

    for (reference, on) in [("1", date(2026, 3, 1)), ("2", date(2026, 3, 31))] {
        let refused = post(&book, reference, on);
        assert!(matches!(refused, Err(StoreError::ClosedPeriod)), "{on}");
    }
    post(&book, "3", date(2026, 2, 28)).unwrap();
    post(&book, "4", date(2026, 4, 1)).unwrap();
    post(&book, "5", date(2025, 3, 15)).unwrap();

    // December ends at the turn of the year.
    book.close_month(date(2026, 12, 1)).unwrap();
    assert!(post(&book, "6", date(2026, 12, 31)).is_err());
    post(&book, "7", date(2027, 1, 1)).unwrap();
}

/// Every table of the lock with a date of its own.
const DATED: [&str; 9] = [
    "journal_entry",
    "cash_row",
    "document",
    "receipt",
    "credit_note",
    "deposit",
    "expense_invoice",
    "supplier_payment",
    "purchase_document",
];

/// Tables that take their date from a parent row, or carry one of a cancellation.
const DEPENDENT: [&str; 5] = [
    "journal_line",
    "receipt_line",
    "document_cancellation",
    "receipt_cancellation",
    "deposit_cancellation",
];

#[test]
fn every_locked_table_refuses_a_write_into_a_closed_month() {
    let (_dir, book) = book();
    // Only the lock is under test, so rows are bare and point at nothing.
    run(&book, "PRAGMA foreign_keys = OFF").unwrap();
    book.close_month(march()).unwrap();

    let mut statement = book
        .connection()
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'trigger' AND sql LIKE '%closed_period%'",
        )
        .unwrap();
    let guarded: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in DATED {
        for operation in ["insert", "update", "delete"] {
            let name = format!("closed_{table}_{operation}");
            assert!(guarded.contains(&name), "{name}");
        }
    }

    for table in DATED {
        // The columns a row cannot be without, filled so that only the date matters.
        let insert = |on: &str| {
            let mut columns = book
                .connection()
                .prepare("SELECT name, type FROM pragma_table_info(?1) WHERE \"notnull\" OR pk")
                .unwrap();
            let columns: Vec<(String, String)> = columns
                .query_map([table], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            let names: Vec<_> = columns.iter().map(|(name, _)| name.as_str()).collect();
            let values: Vec<_> = columns
                .iter()
                .map(|(name, kind)| match (name.as_str(), kind.as_str()) {
                    ("date", _) => format!("'{on}'"),
                    (_, "INTEGER") => "1".to_owned(),
                    _ => "'x'".to_owned(),
                })
                .collect();
            run(
                &book,
                &format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    names.join(", "),
                    values.join(", ")
                ),
            )
        };
        run(&book, "PRAGMA ignore_check_constraints = ON").unwrap();
        let refused = insert("2026-03-10");
        assert!(
            matches!(refused, Err(StoreError::ClosedPeriod)),
            "{table}: {refused:?}"
        );

        insert("2026-04-10").unwrap_or_else(|error| panic!("{table}: {error}"));
        let moved = run(&book, &format!("UPDATE {table} SET date = '2026-03-10'"));
        assert!(matches!(moved, Err(StoreError::ClosedPeriod)), "{table}");

        // A row that was already there when the month was closed.
        book.close_month(date(2026, 4, 1)).unwrap();
        for sql in [
            format!("UPDATE {table} SET date = '2026-05-01'"),
            format!("DELETE FROM {table}"),
        ] {
            let refused = run(&book, &sql);
            assert!(matches!(refused, Err(StoreError::ClosedPeriod)), "{sql}");
        }
        book.reopen_month(date(2026, 4, 1), "test", "next table")
            .unwrap();
    }

    // Parents dated in March, written while it was open.
    book.reopen_month(march(), "test", "seed").unwrap();
    for sql in [
        "UPDATE journal_entry SET id = 1, date = '2026-03-10'",
        "UPDATE receipt SET number = 1, date = '2026-03-10'",
        "UPDATE document SET id = 1, date = '2026-03-10'",
        "UPDATE deposit SET number = 1, kind = 'x', date = '2026-03-10'",
    ] {
        run(&book, sql).unwrap();
    }
    book.close_month(march()).unwrap();
    for (table, sql) in DEPENDENT.into_iter().zip([
        "INSERT INTO journal_line (entry_id, line_no, account, side, amount) \
         VALUES (1, 1, 1000, 'debit', 1)",
        "INSERT INTO receipt_line (receipt_number, line_no, method, amount) \
         VALUES (1, 1, 'x', 1)",
        "INSERT INTO document_cancellation (document_id, date, reason) \
         VALUES (1, '2026-05-01', 'x')",
        "INSERT INTO receipt_cancellation (receipt_number, date, reason) \
         VALUES (1, '2026-05-01', 'x')",
        "INSERT INTO deposit_cancellation (kind, number, date, reason) \
         VALUES ('x', 1, '2026-05-01', 'x')",
    ]) {
        let refused = run(&book, sql);
        assert!(
            matches!(refused, Err(StoreError::ClosedPeriod)),
            "{table}: {refused:?}"
        );
    }
}

#[test]
fn reopening_needs_a_reason_and_leaves_who_and_why() {
    let (_dir, book) = book();
    let id = post(&book, "1", date(2026, 3, 5)).unwrap();
    assert!(matches!(
        book.reopen_month(march(), "dana", "late invoice"),
        Err(StoreError::MonthNotClosed(_))
    ));
    book.close_month(march()).unwrap();
    assert!(matches!(
        book.close_month(march()),
        Err(StoreError::MonthAlreadyClosed(_))
    ));
    assert_eq!(
        book.entry_detail(id).unwrap().locks,
        [EntryLock::ClosedMonth("2026-03".to_owned())]
    );

    assert!(matches!(
        book.reopen_month(march(), "dana", "  "),
        Err(StoreError::EmptyMonthReason)
    ));
    assert!(matches!(
        book.reopen_month(march(), " ", "late invoice"),
        Err(StoreError::Opening(OpeningError::EmptyUser))
    ));
    assert!(book.closed_months().unwrap().contains("2026-03"));
    assert!(book.month_audit_log().unwrap().is_empty());

    book.reopen_month(march(), "dana", "late invoice").unwrap();
    assert!(book.closed_months().unwrap().is_empty());
    post(&book, "2", date(2026, 3, 6)).unwrap();
    let audit = book.month_audit_log().unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (&*audit[0].user, &*audit[0].month, &*audit[0].reason),
        ("dana", "2026-03", "late invoice")
    );
    assert!(run(&book, "DELETE FROM month_audit").is_err());
    assert!(run(&book, "UPDATE month_audit SET reason = 'x'").is_err());
}
