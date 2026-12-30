use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

const BOOK: &str = "514000009";

fn run(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(["--db", "auden.db"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// Runs a command line of space separated words on the book.
fn ok(dir: &Path, line: &str) -> String {
    let mut args = vec!["--book", BOOK];
    args.extend(line.split_whitespace());
    run(dir, &args)
}

/// A book with two customers on one receivable card.
fn book(entries: &[&str]) -> TempDir {
    let dir = TempDir::new().unwrap();
    run(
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
    let setup = [
        "account sort-code --code 1 --name מאזן --class לא-בדוח",
        "account sort-code --code 2 --name מכירות --class חייבות",
        "account add --code 100 --name לקוחות --type נכס --sort-code 1",
        "account add --code 110 --name קופה --type נכס --sort-code 1",
        "account add --code 200 --name הכנסות --type הכנסה --sort-code 2",
        "account add --code 300 --name מעמ --type התחייבות --sort-code 1",
        "doc settings --receivable 100 --income 200 --vat-account 300 --cash 110",
        "customer add --name דנה --type customer",
        "customer add --name יוסי --type customer",
    ];
    for line in setup.iter().chain(entries) {
        ok(dir.path(), line);
    }
    dir
}

const SALE: &str = "doc add --type invoice --date 2026-03-01 --customer 1 --line ייעוץ|1|100";
const PAID: &str = "journal post --date 2026-04-01 --ref 78 --debit 110:118 --credit 100:118";

#[test]
fn a_dry_run_writes_nothing_and_the_second_apply_adds_none() {
    let dir = book(&[SALE, PAID]);
    let dir = dir.path();
    let open = ok(dir, "card lines 100 --open");

    assert_eq!(ok(dir, "card auto 100"), "הצעה: j1.1 j2.2\n");
    assert_eq!(ok(dir, "card lines 100 --open"), open);
    assert_eq!(ok(dir, "card auto 100 --days 30"), "לא נמצאו התאמות\n");

    let applied = ok(dir, "card auto 100 --apply --user omer");
    assert_eq!(applied, "נרשמה התאמה מספר 1: j1.1 j2.2\n");
    assert_eq!(ok(dir, "card lines 100 --open"), "לא נמצאו שורות\n");
    let again = ok(dir, "card auto 100 --apply --user omer");
    assert_eq!(again, "לא נמצאו התאמות\n");
    assert_eq!(ok(dir, "card check"), "כל ההתאמות תקינות\n");
}

#[test]
fn two_identical_candidates_stay_open() {
    let dir = book(&[SALE, SALE, PAID]);
    let dir = dir.path();
    let open = ok(dir, "card lines 100 --open");

    let applied = ok(dir, "card auto 100 --apply --user omer");
    assert_eq!(applied, "לא נמצאו התאמות\n");
    assert_eq!(ok(dir, "card lines 100 --open"), open);
}

#[test]
fn a_match_between_two_customers_is_refused() {
    let dir = book(&[
        SALE,
        "receipt add --customer 2 --date 2026-03-05 --pay cash|118",
    ]);
    let dir = dir.path();
    let open = ok(dir, "card lines 100 --open");
    assert_eq!(open.lines().count(), 2, "{open}");

    let applied = ok(dir, "card auto 100 --apply --user omer");
    assert_eq!(applied, "לא נמצאו התאמות\n");
    assert_eq!(ok(dir, "card lines 100 --open"), open);
}
