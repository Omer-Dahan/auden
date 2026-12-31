use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

const BOOK: &str = "514000009";
const OTHER: &str = "000000018";

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn auden(dir: &Path, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn in_book(dir: &Path, book: &str, args: &[&str]) -> String {
    let mut full = vec!["--book", book];
    full.extend_from_slice(args);
    auden(dir, &full)
}

fn maintain(dir: &Path, book: &str, args: &[&str]) -> String {
    let mut full = vec!["maintenance"];
    full.extend_from_slice(args);
    in_book(dir, book, &full)
}

/// The error of a maintenance command that must fail.
fn refused(dir: &Path, args: &[&str]) -> String {
    let mut full = vec!["--book", BOOK, "maintenance"];
    full.extend_from_slice(args);
    let output = run(dir, &full);
    assert!(!output.status.success(), "{args:?} succeeded");
    String::from_utf8(output.stderr).unwrap()
}

fn add_business(dir: &Path, number: &str) {
    auden(
        dir,
        &[
            "business",
            "add",
            "--name",
            "בנייה",
            "--number",
            number,
            "--type",
            "חברה",
        ],
    );
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

/// A directory in the exchange format with every kind of record.
const FILES: [(&str, &str); 4] = [
    (
        "accounts.csv",
        "code,name,type,side,sort_code,vat_code,section\n\
         100,לקוחות,asset,debit,,,\n\
         300,הון,equity,credit,,,\n\
         400,\"מכירות, כללי\",income,credit,7,,הכנסות\n",
    ),
    (
        "cards.csv",
        "name,type,tax_id,address,city,contact,phone,email,payment_days,withholding,active,vat_dealer\n\
         דנה,customer,000000018,הרצל 1,חיפה,,050,a@b.co,30,5.5,1,1\n\
         ספק בע\"מ,supplier,,,,,,,0,0,0,\n",
    ),
    (
        "items.csv",
        "number,name,part_number,unit,cost,price,vat_code,group,active\n\
         1,ברז,A-1,יח,10.00,25.50,,אינסטלציה,1\n",
    ),
    (
        "journal.csv",
        "reference,number,date,description,status,account,side,amount,project\n\
         הוראה,1,2025-03-01,מכירה,open,100,debit,118.00,\n\
         הוראה,1,2025-03-01,מכירה,open,400,credit,118.00,\n",
    ),
];

fn with_data() -> TempDir {
    let dir = TempDir::new().unwrap();
    add_business(dir.path(), BOOK);
    let source = dir.path().join("in");
    std::fs::create_dir(&source).unwrap();
    for (name, text) in FILES {
        write(&source, name, text);
    }
    maintain(dir.path(), BOOK, &["foreign-import", "--from", "in"]);
    dir
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn foreign_export_and_import_round_trip() {
    let dir = with_data();
    let path = dir.path();

    maintain(path, BOOK, &["foreign-export", "--to", "out"]);
    for (name, text) in FILES {
        let written = read(&path.join("out"), name);
        let written = written.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        // The export quotes a field that holds a quote.
        assert_eq!(
            written,
            text.replace("ספק בע\"מ", "\"ספק בע\"\"מ\""),
            "{name}"
        );
    }
    add_business(path, OTHER);
    let done = maintain(path, OTHER, &["foreign-import", "--from", "out"]);
    assert!(done.contains("פקודות יומן: נוספו 1"), "{done}");
    let again = maintain(path, OTHER, &["foreign-import", "--from", "out"]);
    assert!(again.contains("כרטיסים: נוספו 0, כבר קיימים 2"), "{again}");
    maintain(path, OTHER, &["foreign-export", "--to", "back"]);
    for (name, _) in FILES {
        assert_eq!(
            read(&path.join("back"), name),
            read(&path.join("out"), name)
        );
    }

    assert!(refused(path, &["foreign-export", "--to", "out"]).contains("כבר קיים"));
}

#[test]
fn moving_to_another_computer_round_trips() {
    let dir = with_data();
    let out = maintain(dir.path(), BOOK, &["pc-export", "--to", "moved"]);
    assert!(out.contains(".auden-backup"));
    let file = std::fs::read_dir(dir.path().join("moved"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();

    let other = TempDir::new().unwrap();
    let from = file.to_str().unwrap();
    maintain(other.path(), BOOK, &["pc-import", "--from", from]);
    let cards = in_book(other.path(), BOOK, &["customer", "list"]);
    assert!(cards.contains("דנה"), "{cards}");

    assert!(refused(other.path(), &["pc-import", "--from", from]).contains("כבר קיים"));
}

#[test]
fn cards_and_items_transfer_between_businesses() {
    let dir = with_data();
    let path = dir.path();
    add_business(path, OTHER);

    let cards = maintain(path, OTHER, &["transfer-cards", "--from", BOOK]);
    assert!(cards.contains("חשבונות: נוספו 3"), "{cards}");
    assert!(cards.contains("כרטיסים: נוספו 2"), "{cards}");
    let items = maintain(path, OTHER, &["transfer-items", "--from", BOOK]);
    assert!(items.contains("פריטים: נוספו 1"), "{items}");
    let shown = in_book(path, OTHER, &["item", "show", "1"]);
    assert!(shown.contains("אינסטלציה"), "{shown}");
}

#[test]
fn text_files_import_accounts_and_items_or_nothing() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    add_business(path, BOOK);
    write(path, "a.txt", "name\tcode\ttype\nקופה\t110\tנכס\n");
    write(path, "i.txt", "number,name,price\n5,צינור,12.5\n");
    write(
        path,
        "bad.txt",
        "code,name,type\n120,בנק,asset\nx,ריק,asset\n",
    );

    let done = maintain(path, BOOK, &["import-accounts", "--file", "a.txt"]);
    assert!(done.contains("נוספו 1"), "{done}");
    let done = maintain(path, BOOK, &["import-items", "--file", "i.txt"]);
    assert!(done.contains("נוספו 1"), "{done}");

    let error = refused(path, &["import-accounts", "--file", "bad.txt"]);
    assert!(error.contains("שורה 3"), "{error}");
    let accounts = in_book(path, BOOK, &["account", "list"]);
    assert!(!accounts.contains("120"), "{accounts}");
}

#[test]
fn documents_and_receipts_keep_their_numbers() {
    let dir = with_data();
    let path = dir.path();
    write(
        path,
        "d.csv",
        "kind,number,date,customer,description,quantity,unit_price,total\n\
         quote,41,2025-04-01,דנה,עבודה,2,50,118\n",
    );
    write(
        path,
        "r.csv",
        "number,date,customer,method,amount\n77,2025-04-02,000000018,cash,100\n",
    );

    for (command, file) in [("import-documents", "d.csv"), ("import-receipts", "r.csv")] {
        let done = maintain(path, BOOK, &[command, "--file", file]);
        assert!(done.contains("נוספו 1"), "{done}");
        let again = maintain(path, BOOK, &[command, "--file", file]);
        assert!(again.contains("כבר קיימים 1"), "{again}");
    }

    write(
        path,
        "wrong.csv",
        "kind,number,date,customer,description,quantity,unit_price,total\n\
         quote,42,2025-04-01,דנה,עבודה,1,50,50\n",
    );
    let error = refused(path, &["import-documents", "--file", "wrong.csv"]);
    assert!(error.contains("שונה מהחישוב"), "{error}");
}

#[test]
fn printer_utilities_and_layout() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    add_business(path, BOOK);

    maintain(path, BOOK, &["printer", "list"]);
    maintain(path, BOOK, &["printer", "set", "Office"]);
    assert_eq!(maintain(path, BOOK, &["printer", "show"]), "Office\n");

    assert!(maintain(path, BOOK, &["utility", "check"]).contains("תקינים"));
    maintain(path, BOOK, &["utility", "compact"]);

    maintain(
        path,
        BOOK,
        &["ui-layout", "set", "--theme", "dark", "--font-size", "16"],
    );
    let shown = maintain(path, BOOK, &["ui-layout", "show"]);
    assert!(shown.contains("dark") && shown.contains("16"), "{shown}");
    assert!(!refused(path, &["ui-layout", "set", "--theme", "pink"]).is_empty());
    maintain(path, BOOK, &["ui-layout", "reset"]);
    assert!(!maintain(path, BOOK, &["ui-layout", "show"]).contains(": dark"));
}

#[test]
fn year_transfer_carries_the_balances() {
    let dir = with_data();
    let out = maintain(
        dir.path(),
        BOOK,
        &["year-transfer", "--year", "2025", "--profit-account", "300"],
    );
    assert!(out.contains("100 | חובה | 118.00"), "{out}");
    assert!(out.contains("300 | זכות | 118.00"), "{out}");
}
