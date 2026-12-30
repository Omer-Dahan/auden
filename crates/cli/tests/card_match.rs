use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

const BOOK: &str = "514000009";

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(["--db", "auden.db"])
        .args(args)
        .output()
        .unwrap()
}

/// Runs a command line of space separated words on the book.
fn ok(dir: &Path, line: &str) -> String {
    let mut args = vec!["--book", BOOK];
    args.extend(line.split_whitespace());
    let output = run(dir, &args);
    assert!(output.status.success(), "{line}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn refused(dir: &Path, line: &str) -> String {
    let mut args = vec!["--book", BOOK];
    args.extend(line.split_whitespace());
    let output = run(dir, &args);
    assert!(!output.status.success(), "{line}: {output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// An invoice of 118.00 and its payment on the receivable card, and a later unpaid invoice.
fn book() -> TempDir {
    let dir = TempDir::new().unwrap();
    let added = run(
        dir.path(),
        &[
            "business",
            "add",
            "--name",
            "בנייה",
            "--number",
            BOOK,
            "--type",
            "חברה",
        ],
    );
    assert!(added.status.success(), "{added:?}");
    for line in [
        "account sort-code --code 1 --name מאזן --class לא-בדוח",
        "account sort-code --code 2 --name מכירות --class חייבות",
        "account add --code 100 --name לקוחות --type נכס --sort-code 1",
        "account add --code 110 --name קופה --type נכס --sort-code 1",
        "account add --code 200 --name הכנסות --type הכנסה --sort-code 2",
        "account add --code 300 --name מעמ --type התחייבות --sort-code 1",
        "doc settings --receivable 100 --income 200 --vat-account 300",
        "customer add --name דנה --type customer",
        "doc add --type invoice --date 2026-03-01 --customer 1 --line ייעוץ|1|100",
        "journal post --date 2026-04-01 --ref 78 --debit 110:118 --credit 100:118",
        "doc add --type invoice --date 2026-05-02 --customer 1 --line ייעוץ|1|50",
    ] {
        ok(dir.path(), line);
    }
    dir
}

/// The ledger, the trial balance, the VAT report and the aging, as CSV bytes.
fn reports(dir: &Path) -> Vec<Vec<u8>> {
    [
        "ledger 100 --from 2026-01-01 --to 2026-12-31",
        "trial-balance --from 2026-01-01 --to 2026-12-31",
        "vat --year 2026",
        "aging --to 2026-12-31",
    ]
    .iter()
    .map(|report| {
        ok(dir, &format!("export {report} --csv out.csv --force"));
        std::fs::read(dir.join("out.csv")).unwrap()
    })
    .collect()
}

#[test]
fn matching_from_the_command_line_leaves_the_reports_as_they_were() {
    let dir = book();
    let dir = dir.path();
    let open = "j1.1 | 2026-03-01 | חובה | 118.00 | לא מותאמת\n\
                j2.2 | 2026-04-01 | זכות | 118.00 | לא מותאמת\n\
                j3.1 | 2026-05-02 | חובה | 59.00 | לא מותאמת\n";
    assert_eq!(ok(dir, "card lines 100"), open);
    let before = reports(dir);

    let matched = ok(dir, "card match 100 --line j1.1 --line j2.2 --user omer");
    assert_eq!(matched, "נרשמה התאמה מספר 1\n");
    assert_eq!(reports(dir), before);
    let unpaid = "j3.1 | 2026-05-02 | חובה | 59.00 | לא מותאמת\n";
    assert_eq!(
        ok(dir, "card lines 100"),
        open.replacen("לא מותאמת", "התאמה 1", 2)
    );
    assert_eq!(ok(dir, "card lines 100 --open"), unpaid);
    // On a date before the payment the sale was still unmatched.
    assert_eq!(
        ok(dir, "card lines 100 --open --to 2026-03-31"),
        "j1.1 | 2026-03-01 | חובה | 118.00 | לא מותאמת\n"
    );
    assert_eq!(ok(dir, "card check"), "כל ההתאמות תקינות\n");

    ok(dir, "card unmatch 1 --user omer");
    assert_eq!(ok(dir, "card lines 100 --open"), open);
    assert_eq!(reports(dir), before);
}

#[test]
fn a_line_of_another_card_or_a_bad_line_is_refused() {
    let dir = book();
    let dir = dir.path();
    let other = refused(dir, "card match 100 --line j1.1 --line j2.1 --user omer");
    assert!(other.contains("j2.1 אינה בחשבון 100"), "{other}");
    let bad = refused(dir, "card match 100 --line 1.1 --line j2.2 --user omer");
    assert!(bad.contains("שורה לא תקינה: 1.1"), "{bad}");
    assert!(!ok(dir, "card lines 100").contains("התאמה"));
}
