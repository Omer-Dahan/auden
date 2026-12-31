//! `auden bank import` over statement files built here, run through the built binary.

use std::fs;
use std::process::{Command, Output};

use rust_xlsxwriter::Workbook;
use tempfile::TempDir;

const NUMBER: &str = "514000009";
const ACCOUNT: &str = "12|600|123456";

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

fn bank(dir: &TempDir, args: &[&str]) -> String {
    ok(dir, &[&["--book", NUMBER, "bank"][..], args].concat())
}

fn import(dir: &TempDir, file: &str) -> String {
    bank(dir, &["import", ACCOUNT, "--file", file])
}

fn page(dir: &TempDir) -> Vec<String> {
    let range = ["--from", "2026-03-01", "--to", "2026-03-31"];
    bank(dir, &[&["page", ACCOUNT][..], &range].concat())
        .lines()
        .skip(2)
        // The id and the matched mark are left out.
        .filter_map(|line| line.split_once(" | "))
        .map(|(_, rest)| rest.rsplit_once(" | ").unwrap().0.to_owned())
        .collect()
}

fn new_account() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let business = ["--number", NUMBER, "--name", "עסק", "--type", "company"];
    ok(&dir, &[&["business", "add"][..], &business].concat());
    let ledger = ["--code", "1100", "--name", "בנק", "--type", "נכס"];
    let add = [&["--book", NUMBER, "account", "add"][..], &ledger].concat();
    ok(&dir, &add);
    bank(&dir, &["add", "--account", ACCOUNT, "--ledger", "1100"]);
    dir
}

/// The bytes of ASCII and Hebrew letters in Windows-1255.
fn windows_1255(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match c {
            'א'..='ת' => (c as u32 - 'א' as u32) as u8 + 0xE0,
            c => u8::try_from(c).unwrap(),
        })
        .collect()
}

#[test]
fn an_xlsx_with_debit_and_credit_columns() {
    let dir = new_account();
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let header = ["תאריך", "תיאור", "אסמכתא", "חובה", "זכות", "יתרה"];
    for (column, title) in header.iter().enumerate() {
        sheet.write(0, column as u16, *title).unwrap();
    }
    sheet.write(1, 0, "02.03.2026").unwrap();
    sheet.write(1, 1, "עמלה").unwrap();
    sheet.write(1, 2, 1001).unwrap();
    sheet.write(1, 3, "1,250.50").unwrap();
    sheet.write(1, 5, 100).unwrap();
    sheet.write(2, 0, "15.03.2026").unwrap();
    sheet.write(2, 1, "העברה").unwrap();
    sheet.write(2, 2, 1002).unwrap();
    sheet.write(2, 4, 300.25).unwrap();
    sheet.write(3, 0, "16.03.2026").unwrap();
    sheet.write(3, 3, 5).unwrap();
    sheet.write(3, 4, 5).unwrap();
    book.save(dir.path().join("page.xlsx")).unwrap();

    let out = import(&dir, "page.xlsx");

    assert!(out.contains("נקלטו: 2"), "{out}");
    assert!(out.contains("שורה 4: שורה עם סכום גם בחובה"), "{out}");
    assert_eq!(
        page(&dir),
        [
            "2026-03-02 | 1250.50 | 0.00 | 1001 | עמלה",
            "2026-03-15 | 0.00 | 300.25 | 1002 | העברה",
        ]
    );
    assert!(import(&dir, "page.xlsx").contains("נקלטו: 0, כבר קיימות: 2"));
}

#[test]
fn a_windows_1255_csv_with_a_signed_column() {
    let dir = new_account();
    let csv = "תאריך,סכום,אסמכתא,תיאור\r\n\
               02.03.2026,\"-1,250.50\",1001,עמלה\r\n\
               2026-03-05,\"1,250.50\",1002,העברה\r\n\
               06.03.2026,1,250.50,1003,פסיק בלי מרכאות\r\n";
    fs::write(dir.path().join("page.csv"), windows_1255(csv)).unwrap();

    let out = import(&dir, "page.csv");

    assert!(out.contains("נקלטו: 2"), "{out}");
    assert!(out.contains("נדחו: 1"), "{out}");
    assert_eq!(
        page(&dir),
        [
            "2026-03-02 | 1250.50 | 0.00 | 1001 | עמלה",
            "2026-03-05 | 0.00 | 1250.50 | 1002 | העברה",
        ]
    );
}

#[test]
fn preview_overlap_and_undo() {
    let dir = new_account();
    let first = "date,amount,ref\n02.03.2026,-5,1\n03.03.2026,10,2\n";
    let second = "date,amount,ref\n03.03.2026,10,2\n04.03.2026,20,3\n";
    fs::write(dir.path().join("first.csv"), first).unwrap();
    fs::write(dir.path().join("second.csv"), second).unwrap();

    let preview = bank(
        &dir,
        &["import", ACCOUNT, "--file", "first.csv", "--preview"],
    );
    assert!(preview.contains("ייקלטו: 2"), "{preview}");
    assert!(preview.contains("2026-03-02 | -5.00 | 1 |"), "{preview}");
    assert!(page(&dir).is_empty());

    assert!(import(&dir, "first.csv").contains("קליטה מספר 1"));
    let again = import(&dir, "first.csv");
    assert!(again.contains("נקלטו: 0, כבר קיימות: 2"), "{again}");
    assert!(!again.contains("קליטה מספר"), "{again}");
    let overlap = import(&dir, "second.csv");
    assert!(overlap.contains("נקלטו: 1, כבר קיימות: 1"), "{overlap}");
    assert_eq!(page(&dir).len(), 3);

    assert!(bank(&dir, &["undo", "2"]).contains("הוסרו 1 שורות"));
    assert_eq!(page(&dir).len(), 2);
    bank(&dir, &["undo", "1"]);
    assert!(page(&dir).is_empty());
    assert!(
        !run(&dir, &["--book", NUMBER, "bank", "undo", "1"])
            .status
            .success()
    );
}
