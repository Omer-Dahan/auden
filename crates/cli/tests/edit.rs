//! The three edit commands, run through the built binary.

use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_store::{BusinessDb, ExpenseAccounts};

const NUMBER: &str = "514000009";

#[test]
fn the_edit_commands_change_the_book_and_log_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auden.db");
    let db = BusinessDb::open(&path).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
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
        (200, AccountType::Liability),
        (210, AccountType::Asset),
        (600, AccountType::Expense),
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
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(200),
        input_vat: Some(210),
    })
    .unwrap();

    let run = |args: &[&str]| {
        let status = Command::new(env!("CARGO_BIN_EXE_auden"))
            .arg("--db")
            .arg(&path)
            .args(["--book", NUMBER])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    };
    let signed = |args: &[&str]| run(&[args, &["--user", "דנה", "--reason", "תיקון"]].concat());

    run(&["customer", "add", "--name", "ספק", "--type", "supplier"]);
    signed(&["customer", "edit", "--cell", "1|city|חיפה"]);
    run(&[
        "journal",
        "post",
        "--date",
        "2026-03-02",
        "--ref",
        "ידני",
        "--debit",
        "600:50",
        "--credit",
        "200:50",
    ]);
    signed(&[
        "journal",
        "edit",
        "--ref",
        "ידני",
        "--description",
        "שכירות",
    ]);
    run(&[
        "expense",
        "add",
        "--supplier",
        "1",
        "--number",
        "A-1",
        "--date",
        "2026-03-05",
        "--line",
        "ציוד|100|600",
    ]);
    signed(&["expense", "edit", "--invoice", "1", "--number", "A-2"]);

    let log: Vec<_> = book
        .edit_audit_log()
        .unwrap()
        .into_iter()
        .map(|row| (row.entity, row.field, row.new))
        .collect();
    let expected = [
        ("customer", "city", "חיפה"),
        ("journal", "description", "שכירות"),
        ("expense", "supplier_number", "A-2"),
    ]
    .map(|(entity, field, new)| (entity.to_owned(), field.to_owned(), new.to_owned()));
    assert_eq!(log, expected);
}
