//! `auden import` over table files built here, run through the built binary.

use std::fs;
use std::process::{Command, Output};

use rust_xlsxwriter::Workbook;
use tempfile::TempDir;

const NUMBER: &str = "514000009";
const CUSTOMER: &str = "לקוח סודי";

const JOURNAL: &str = "תאריך,חשבון חובה,חשבון זכות,סכום,אסמכתא,הערה\n\
    05/02/2026,1100,8000,118.00,101,סוד\n\
    25/02/2026,1100,8000,32.50,102,\n\
    01/03/2026,8000,1100,10.00,103,\n";

fn run(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(dir.path().join("auden.db"))
        .args(args)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn ok(dir: &TempDir, args: &[&str]) -> String {
    let output = run(dir, args);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}\n{stdout}{stderr}");
    stdout
}

fn in_book(dir: &TempDir, args: &[&str]) -> String {
    ok(dir, &[&["--book", NUMBER][..], args].concat())
}

fn import(dir: &TempDir, preview: &str) -> String {
    let plan = preview
        .lines()
        .find_map(|line| line.strip_prefix("תוכנית: "))
        .unwrap();
    ok(dir, &["import", "run", plan])
}

fn write_customers(dir: &TempDir) {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let rows = [
        ["מספר לקוח", "שם", "טלפון", "צבע"],
        ["1", CUSTOMER, "050-1234567", "כחול"],
        ["2", "חברה שנייה", "03-7654321", "אדום"],
    ];
    for (at, row) in rows.iter().enumerate() {
        for (column, value) in row.iter().enumerate() {
            sheet.write(at as u32, column as u16, *value).unwrap();
        }
    }
    book.save(dir.path().join("customers.xlsx")).unwrap();
}

fn business() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let add = ["business", "add", "--name", "עסק", "--number", NUMBER];
    ok(&dir, &[&add[..], &["--type", "company"]].concat());
    for (code, name, kind) in [("1100", "לקוחות", "asset"), ("8000", "הכנסות", "income")]
    {
        let add = ["account", "add", "--code", code, "--name", name];
        in_book(&dir, &[&add[..], &["--type", kind]].concat());
    }
    dir
}

#[test]
fn previews_imports_checks_the_balance_and_adds_nothing_twice() {
    let dir = business();
    write_customers(&dir);
    fs::write(dir.path().join("journal.csv"), JOURNAL).unwrap();

    let cards = in_book(&dir, &["import", "preview", "customers.xlsx"]);
    assert!(cards.contains("(cards)"), "{cards}");
    assert!(cards.contains("כרטיסים | 2 | 2 | 0 | 0"), "{cards}");
    assert!(
        !cards.contains(CUSTOMER) && !cards.contains("1234567"),
        "{cards}"
    );
    // The open column comes first.
    let header = cards
        .lines()
        .position(|l| l.starts_with("עמודה |"))
        .unwrap();
    assert!(cards.lines().nth(header + 1).unwrap().starts_with("צבע |"));
    assert!(import(&dir, &cards).contains("כרטיסים | 2 | 2 | 0 | 0"));

    let save = ["import", "map", "journal.csv", "--set", "הערה=description"];
    in_book(&dir, &[&save[..], &["--save", "יומן"]].concat());
    assert!(in_book(&dir, &["import", "template", "list"]).contains("יומן"));
    let shown = in_book(&dir, &["import", "template", "show", "יומן"]);
    assert!(shown.contains("הערה | description"), "{shown}");

    let journal = in_book(&dir, &["import", "preview", "journal.csv"]);
    for line in [
        "תבנית: יומן",
        "פקודות יומן | 3 | 3 | 0 | 0",
        "סה\"כ תנועות יומן: 160.50",
        "טווח תאריכים: 2026-02-05 עד 2026-03-01",
    ] {
        assert!(journal.contains(line), "{line}\n{journal}");
    }
    assert!(!journal.contains("סוד"), "{journal}");
    let report = import(&dir, &journal);
    for line in [
        "1100 | 140.50 | 140.50 | כן",
        "8000 | -140.50 | -140.50 | כן",
        "כל 2 החשבונות תואמים למקור",
    ] {
        assert!(report.contains(line), "{line}\n{report}");
    }

    for (file, line) in [
        ("customers.xlsx", "כרטיסים | 2 | 0 | 2 | 0"),
        ("journal.csv", "פקודות יומן | 3 | 0 | 3 | 0"),
    ] {
        let again = in_book(&dir, &["import", "preview", file]);
        let second = import(&dir, &again);
        assert!(second.contains(line), "{line}\n{second}");
    }
    let list = in_book(&dir, &["import", "list"]);
    assert_eq!(list.lines().filter(|l| l.ends_with("נוספו 0")).count(), 2);
}

#[test]
fn unreadable_rows_go_to_a_file_that_keeps_the_template() {
    let dir = business();
    let bad = JOURNAL.replace("32.50", "שגוי");
    fs::write(dir.path().join("journal.csv"), bad).unwrap();
    let save = ["import", "map", "journal.csv", "--set", "#6=description"];
    in_book(&dir, &[&save[..], &["--save", "יומן"]].concat());

    let output = run(
        &dir,
        &["--book", NUMBER, "import", "preview", "journal.csv"],
    );
    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.contains("שגוי"), "{stdout}");
    let file = stdout
        .lines()
        .find_map(|line| line.strip_prefix("השורות שנדחו נכתבו לקובץ: "))
        .unwrap();
    let rejected = fs::read_to_string(dir.path().join(file)).unwrap();
    assert_eq!(rejected.lines().count(), 2, "{rejected}");
    assert!(rejected.contains("\"102\""), "{rejected}");

    fs::write(
        dir.path().join("fixed.csv"),
        rejected.replace("שגוי", "32.50"),
    )
    .unwrap();
    let fixed = in_book(&dir, &["import", "preview", "fixed.csv"]);
    assert!(fixed.contains("תבנית: יומן"), "{fixed}");
    assert!(import(&dir, &fixed).contains("פקודות יומן | 1 | 1 | 0 | 0"));
}
