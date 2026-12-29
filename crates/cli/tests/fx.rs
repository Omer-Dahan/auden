//! Exchange rates and the imported documents reports, run through the built binary.

use std::process::{Command, Output};

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_store::{BookDb, BusinessDb};
use tempfile::TempDir;

const NUMBER: &str = "514000009";

fn small_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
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
    for (code, kind) in [(200, AccountType::Liability), (600, AccountType::Expense)] {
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

fn run(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(dir.path().join("auden.db"))
        .args(["--book", NUMBER])
        .args(args)
        .output()
        .unwrap()
}

fn ok(dir: &TempDir, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(output.status.success(), "{args:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn imported_document_reports_list_only_imported_documents_in_the_period() {
    let (dir, book) = small_book();
    for (date, reference) in [
        ("2026-03-02", "A1"),
        ("2026-04-02", "A2"),
        ("2026-03-05", "A3"),
    ] {
        ok(
            &dir,
            &[
                "journal",
                "post",
                "--date",
                date,
                "--ref",
                reference,
                "--description",
                "ציוד",
                "--debit",
                "600:80",
                "--credit",
                "200:80",
            ],
        );
    }
    // A3 was typed in by hand, so it has no image.
    for reference in ["A1", "A2"] {
        book.attach_imported_document(reference, 1, 200, &format!("scans/{reference}.pdf"))
            .unwrap();
    }

    let march = ["--from", "2026-03-01", "--to", "2026-03-31"];
    let docs = ok(&dir, &[&["report", "imported-docs"][..], &march].concat());
    assert!(docs.contains("2026-03-02 | A1 | 1 | 200 חשבון 200 | 80.00 | scans/A1.pdf"));
    assert!(docs.contains("מספר מסמכים: 1"));
    assert!(ok(&dir, &["report", "imported-docs"]).contains("מספר מסמכים: 2"));

    let journal = ok(
        &dir,
        &[&["report", "imported-journal"][..], &march].concat(),
    );
    assert!(journal.contains("2026-03-02 | 600 חשבון 600 | A1 1 | ציוד | חובה | 80.00"));
    assert!(journal.contains("2026-03-02 | 200 חשבון 200 | A1 1 | ציוד | זכות | 80.00"));
    assert!(journal.contains("מספר שורות: 2"));
}

#[test]
fn rates_and_codes_round_trip_and_a_missing_rate_is_refused() {
    let (dir, _book) = small_book();
    let set = |date: &str, rate: &str| {
        ok(
            &dir,
            &[
                "fx", "rate", "set", "--code", "usd", "--date", date, "--rate", rate,
            ],
        );
    };
    set("2026-03-01", "3.6");
    set("2026-03-01", "3.72");
    set("2026-03-09", "3.8");

    let list = ok(
        &dir,
        &["fx", "rate", "list", "--code", "USD", "--to", "2026-03-05"],
    );
    assert!(list.contains("USD | 2026-03-01 | 3.72"));
    assert!(list.contains("מספר שערים: 1"));

    ok(
        &dir,
        &[
            "fx",
            "code",
            "add",
            "--code",
            "USD",
            "--name",
            "דולר אמריקאי",
        ],
    );
    ok(
        &dir,
        &["fx", "code", "add", "--code", "thb", "--name", "באט"],
    );
    let codes = ok(&dir, &["fx", "code", "list"]);
    assert!(codes.contains("USD | דולר אמריקאי") && codes.contains("THB | באט"));

    ok(
        &dir,
        &["customer", "add", "--name", "דנה", "--type", "customer"],
    );
    let quote = |date: &str| {
        run(
            &dir,
            &[
                "doc",
                "add",
                "--type",
                "quote",
                "--date",
                date,
                "--customer",
                "1",
                "--currency",
                "USD",
                "--line",
                "ייעוץ|1|100",
            ],
        )
    };
    let refused = quote("2026-03-02");
    assert!(!refused.status.success());
    let message = String::from_utf8(refused.stderr).unwrap();
    assert!(
        message.contains("לא נקלט שער USD לתאריך 02/03/2026"),
        "{message}"
    );

    assert!(quote("2026-03-01").status.success());
    let shown = ok(&dir, &["doc", "show", "quote", "1"]);
    assert!(shown.contains("372.00"), "{shown}");
    assert!(shown.contains("לפי שער 3.72"), "{shown}");
}
