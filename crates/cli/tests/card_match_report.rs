use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

const BOOK: &str = "514000009";

/// Runs a command line of space separated words and returns its output.
fn ok(dir: &Path, line: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(["--db", "auden.db", "--book", BOOK])
        .args(line.split_whitespace())
        .output()
        .unwrap();
    assert!(output.status.success(), "{line}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn book() -> TempDir {
    let dir = TempDir::new().unwrap();
    for line in [
        "business add --name בנייה --number 514000009 --type חברה",
        "account sort-code --code 1 --name מאזן --class לא-בדוח",
        "account add --code 100 --name לקוחות --type נכס --sort-code 1",
        "account add --code 110 --name קופה --type נכס --sort-code 1",
        "account add --code 400 --name הון --type הון --sort-code 1",
    ] {
        ok(dir.path(), line);
    }
    dir
}

/// The report as of `to`, after checking that its open lines add up to the ledger balance.
fn report(dir: &Path, to: &str) -> String {
    let report = ok(dir, &format!("report card-match 100 --to {to}"));
    let ledger = ok(dir, &format!("report ledger 100 --from {to} --to {to}"));
    let closing = ledger
        .lines()
        .find_map(|line| line.strip_prefix("יתרת סגירה: "))
        .unwrap();
    let amounts = |label: &str| -> [i64; 2] {
        let row = report.lines().find(|l| l.starts_with(label)).unwrap();
        let mut cells = row.rsplit('|').map(agorot);
        let credit = cells.next().unwrap();
        [cells.next().unwrap(), credit]
    };
    let [debit, credit] = amounts("סה\"כ פתוחות");
    let control = agorot(closing) * if closing.ends_with("זכות") { -1 } else { 1 };
    assert_eq!(debit - credit, control, "{report}{ledger}");
    let [debit, credit] = amounts("יתרת הכרטסת");
    assert_eq!(debit - credit, control, "{report}{ledger}");
    report
}

fn agorot(cell: &str) -> i64 {
    let digits: String = cell.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}

#[test]
fn a_group_across_two_years_and_a_typed_opening_balance() {
    let dir = book();
    let dir = dir.path();
    for line in [
        "journal post --date 2025-11-01 --ref 1 --debit 100:118 --credit 400:118",
        "journal post --date 2026-02-01 --ref 2 --debit 110:118 --credit 100:118",
        "journal post --date 2026-03-01 --ref 3 --debit 100:59 --credit 400:59",
        // 118.00 of the invoice above and 40.00 from before the books.
        "opening set --year 2026 --account 100 --amount 15800 --side debit",
        "opening set --year 2026 --account 400 --amount 15800 --side credit",
        "card match 100 --line j1.1 --line j2.2 --user omer",
    ] {
        ok(dir, line);
    }

    let before = report(dir, "2025-12-31");
    assert!(
        before.contains("פתוחה | j1.1 | 2025-11-01 | 1 | 118.00 ₪ | \n"),
        "{before}"
    );
    assert!(!before.contains("התאמה 1"), "{before}");
    assert!(
        before.contains("סה\"כ פתוחות |  |  |  | 118.00 ₪ | 0.00 ₪"),
        "{before}"
    );

    let after = report(dir, "2026-12-31");
    assert!(
        after.contains("התאמה 1 | j1.1 | 2025-11-01 | 1 | 118.00 ₪ | \n"),
        "{after}"
    );
    assert!(
        after.contains("התאמה 1 | j2.2 | 2026-02-01 | 2 |  | 118.00 ₪\n"),
        "{after}"
    );
    assert!(after.contains("פתוחה | j3.1 |"), "{after}");
    // The typed 158.00 replaces the 118.00 line of 2025 and is not counted on top of it.
    assert!(
        after.contains("שאינה מפורטת בשורות |  |  |  | 40.00 ₪ | \n"),
        "{after}"
    );
    assert!(
        after.contains("יתרת הכרטסת |  |  |  | 99.00 ₪ | \n"),
        "{after}"
    );

    ok(dir, "export card-match 100 --to 2026-12-31 --csv card.csv");
    let csv = std::fs::read_to_string(dir.join("card.csv")).unwrap();
    assert!(csv.starts_with('\u{feff}'), "{csv}");
    assert!(csv.contains("j3.1") && csv.contains("99.00"), "{csv}");
}
