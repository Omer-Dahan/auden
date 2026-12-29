//! The two search commands, run through the built binary on a small book.

use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::bank::StatementEntry;
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::journal::parse_date;
use auden_core::vat::{SortCode, VatClass};
use auden_store::{BankAccount, BusinessDb};

const NUMBER: &str = "514000009";

#[test]
fn the_search_commands_print_only_the_matching_rows() {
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
    book.add_sort_code(&SortCode {
        code: 7,
        name: "הוצאות".to_owned(),
        class: VatClass::Input,
        vat_rate: 1800,
    })
    .unwrap();
    for (code, kind, sort_code) in [
        (100, AccountType::Asset, None),
        (600, AccountType::Expense, Some(7)),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    let bank = BankAccount {
        bank: 12,
        branch: 1,
        number: 555,
    };
    book.add_bank_account(bank, 100).unwrap();
    for (date, amount, reference, description) in [
        ("2026-03-02", -5000, "CHK-1", "שכירות מרץ"),
        ("2026-03-09", 12000, "DEP-2", "הפקדה"),
        ("2026-04-02", -5000, "CHK-3", "שכירות אפריל"),
    ] {
        book.add_statement_row(
            bank,
            &StatementEntry {
                value_date: parse_date(date).unwrap(),
                amount,
                reference: reference.to_owned(),
                description: description.to_owned(),
            },
        )
        .unwrap();
    }

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_auden"))
            .arg("--db")
            .arg(&path)
            .args(["--book", NUMBER])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    for (date, reference, amount, description) in [
        ("2026-03-02", "CHK-1", "50", "שכירות מרץ"),
        ("2026-03-20", "INV-9", "80", "ציוד"),
        ("2026-04-02", "CHK-3", "50", "שכירות אפריל"),
    ] {
        run(&[
            "journal",
            "post",
            "--date",
            date,
            "--ref",
            reference,
            "--description",
            description,
            "--debit",
            &format!("600:{amount}"),
            "--credit",
            &format!("100:{amount}"),
        ]);
    }
    // The title and the column names come first, the count last.
    let rows = |command: &str, filters: &[&str]| {
        let period = ["--from", "2026-03-01", "--to", "2026-03-31"];
        let text = run(&[&["report", command][..], &period, filters].concat());
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines[2..lines.len() - 1].to_vec()
    };

    assert_eq!(rows("find-entries", &[]).len(), 4);
    assert_eq!(rows("find-entries", &["--account", "600"]).len(), 2);
    assert_eq!(rows("find-entries", &["--sort-code", "7"]).len(), 2);
    assert_eq!(rows("find-entries", &["--ref", "inv"]).len(), 2);
    assert_eq!(rows("find-entries", &["--description", "שכירות"]).len(), 2);
    let found = rows("find-entries", &["--amount", "80", "--account", "100"]);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("INV-9") && found[0].contains("80.00"));

    assert_eq!(rows("find-bank", &[]).len(), 2);
    assert_eq!(rows("find-bank", &["--account", "12|1|555"]).len(), 2);
    assert_eq!(rows("find-bank", &["--sort-code", "7"]).len(), 0);
    assert_eq!(rows("find-bank", &["--ref", "dep"]).len(), 1);
    assert_eq!(rows("find-bank", &["--description", "הפקדה"]).len(), 1);
    let found = rows("find-bank", &["--amount", "50"]);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("CHK-1") && found[0].contains("50.00"));
}
