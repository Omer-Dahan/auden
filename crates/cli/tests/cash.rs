//! The cash register commands, run through the built binary.

use std::path::{Path, PathBuf};
use std::process::Command;

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_store::{BankAccount, BusinessDb, PaymentAccounts};
use tempfile::TempDir;

const NUMBER: &str = "514000009";

/// A book with one donor, the payment accounts and one bank account.
fn new_book() -> (TempDir, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auden.db");
    let db = BusinessDb::open(&path).unwrap();
    let number: BusinessNumber = NUMBER.parse().unwrap();
    db.add_business(&Business {
        name: "עמותה".to_owned(),
        number: number.clone(),
        kind: BusinessType::Exempt,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Exempt.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for code in [100, 101] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: AccountType::Asset.normal_side(),
            kind: AccountType::Asset,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(100),
        ..PaymentAccounts::default()
    })
    .unwrap();
    book.add_bank_account(
        BankAccount {
            bank: 12,
            branch: 1,
            number: 555,
        },
        101,
    )
    .unwrap();
    let donor = book
        .add_customer(&Customer {
            name: "דנה".to_owned(),
            kind: CardKind::Customer,
            tax_id: None,
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 0,
            withholding: WithholdingRate::default(),
            active: true,
            vat_dealer: None,
        })
        .unwrap();
    (dir, path, donor.to_string())
}

fn try_run(path: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_auden"))
        .arg("--db")
        .arg(path)
        .args(["--book", NUMBER])
        .args(args)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

fn run(path: &Path, args: &[&str]) -> String {
    let (ok, text) = try_run(path, args);
    assert!(ok, "{args:?}");
    text
}

fn add_receipt(path: &Path, donor: &str, amount: &str, extra: &[&str]) {
    let pay = format!("cash|{amount}");
    let args = [
        "receipt",
        "add",
        "--date",
        "2026-03-05",
        "--customer",
        donor,
        "--pay",
        &pay,
    ];
    run(path, &[&args[..], extra].concat());
}

fn set_donation_income_account(path: &Path) {
    let number: BusinessNumber = NUMBER.parse().unwrap();
    let book = BusinessDb::open(path).unwrap().open_book(&number).unwrap();
    book.add_account(&Account {
        code: 102,
        name: "תרומות".to_owned(),
        side: AccountType::Income.normal_side(),
        kind: AccountType::Income,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    })
    .unwrap();
    let mut institution = book.institution().unwrap();
    institution.donation_income_account = Some(102);
    book.save_institution(&institution).unwrap();
}

const PERIOD: [&str; 4] = ["--from", "2026-03-01", "--to", "2026-03-31"];

#[test]
fn a_copied_receipt_keeps_its_lines() {
    let (_dir, path, donor) = new_book();
    add_receipt(&path, &donor, "40", &["--pay", "transfer|10"]);
    let text = run(&path, &["receipt", "copy", "1", "--date", "2026-03-20"]);
    assert!(text.contains("לקבלה 2") && text.contains("50.00"), "{text}");
    let list = run(&path, &[&["receipt", "list"][..], &PERIOD].concat());
    let copy = list.lines().find(|l| l.starts_with("2 |")).unwrap();
    assert!(copy.contains("2026-03-20"), "{copy}");
    assert!(copy.contains("40.00") && copy.contains("10.00"), "{copy}");
}

#[test]
fn a_copied_deposit_keeps_its_lines_once_the_original_is_cancelled() {
    let (_dir, path, donor) = new_book();
    add_receipt(&path, &donor, "40", &[]);
    add_receipt(&path, &donor, "60", &[]);
    run(
        &path,
        &[
            "deposit",
            "add",
            "--type",
            "cash",
            "--date",
            "2026-03-06",
            "--account",
            "12|1|555",
            "--line",
            "1|1",
            "--line",
            "2|1",
        ],
    );
    let copy = ["deposit", "copy", "1", "--date", "2026-03-08"];
    assert!(!try_run(&path, &copy).0);
    run(
        &path,
        &[
            "deposit",
            "cancel",
            "1",
            "--reason",
            "טעות",
            "--date",
            "2026-03-07",
        ],
    );
    let text = run(&path, &copy);
    assert!(text.contains("100.00"), "{text}");
    let show = run(&path, &["deposit", "show", "2"]);
    assert!(show.contains("1 | 1 | 40.00") && show.contains("2 | 1 | 60.00"));
}

#[test]
fn the_receipts_report_totals_live_receipts() {
    let (_dir, path, donor) = new_book();
    add_receipt(&path, &donor, "40", &[]);
    add_receipt(&path, &donor, "60", &[]);
    run(
        &path,
        &[
            "receipt",
            "cancel",
            "receipt",
            "2",
            "--reason",
            "טעות",
            "--date",
            "2026-03-07",
        ],
    );
    let text = run(&path, &[&["receipt", "report"][..], &PERIOD].concat());
    assert!(text.contains("מבוטלת"), "{text}");
    assert!(text.contains("קבלות: 1, סה\"כ 40.00"), "{text}");
}

#[test]
fn the_deposits_report_totals_live_deposits_of_a_type() {
    let (_dir, path, donor) = new_book();
    add_receipt(&path, &donor, "40", &[]);
    run(
        &path,
        &[
            "deposit",
            "add",
            "--type",
            "cash",
            "--date",
            "2026-03-06",
            "--account",
            "12|1|555",
            "--line",
            "1|1",
        ],
    );
    let report = |kind: &str| {
        let args = [&["deposit", "report", "--type", kind][..], &PERIOD].concat();
        run(&path, &args)
    };
    assert!(report("cash").contains("הפקדות: 1, סה\"כ 40.00"));
    assert!(report("cheque").contains("הפקדות: 0, סה\"כ 0.00"));
}

#[test]
fn the_donations_summary_counts_only_section_46_receipts() {
    let (_dir, path, donor) = new_book();
    let set = ["receipt", "settings", "set", "receipt-type"];
    run(&path, &[&set[..], &["1", "תרומה", "--section46"]].concat());
    run(&path, &[&set[..], &["2", "דמי חבר"]].concat());
    run(
        &path,
        &["receipt", "settings", "section46-until", "2027-12-31"],
    );
    set_donation_income_account(&path);
    add_receipt(&path, &donor, "40", &["--type", "1"]);
    add_receipt(&path, &donor, "60", &["--type", "2"]);
    add_receipt(&path, &donor, "5", &[]);
    run(
        &path,
        &["receipt", "copy", "5000001", "--date", "2026-03-09"],
    );
    let text = run(&path, &["receipt", "donations", "--year", "2026"]);
    assert!(text.contains("2027-12-31"), "{text}");
    assert!(text.contains("תורמים: 1, סה\"כ תרומות 80.00"), "{text}");
    let csv = _dir.path().join("donations.csv");
    let csv_path = csv.display().to_string();
    run(
        &path,
        &["export", "donations", "--year", "2026", "--csv", &csv_path],
    );
    assert!(std::fs::read_to_string(csv).unwrap().contains("80.00"));
    let letters = _dir.path().join("letters").display().to_string();
    let printed = run(
        &path,
        &[
            "receipt",
            "donations",
            "--year",
            "2026",
            "--letter",
            &letters,
        ],
    );
    assert!(printed.contains("-letter.pdf"), "{printed}");
}

#[test]
fn the_cash_settings_keep_each_table_apart() {
    let (_dir, path, donor) = new_book();
    for list in ["receipt-type", "deposit-type", "bank", "payment-type"] {
        let name = format!("שם {list}");
        run(&path, &["receipt", "settings", "set", list, "7", &name]);
        let text = run(&path, &["receipt", "settings", "list", list]);
        assert!(text.contains(&format!("7 | {name}")), "{text}");
    }
    run(&path, &["receipt", "settings", "remove", "bank", "7"]);
    let banks = run(&path, &["receipt", "settings", "list", "bank"]);
    assert!(!banks.contains("7 |"), "{banks}");
    // A receipt type in use stays, and an unknown one takes no receipt.
    add_receipt(&path, &donor, "40", &["--type", "7"]);
    assert!(
        !try_run(
            &path,
            &["receipt", "settings", "remove", "receipt-type", "7"]
        )
        .0
    );
    let unknown = [
        "receipt",
        "add",
        "--date",
        "2026-03-05",
        "--customer",
        &donor,
        "--pay",
        "cash|1",
        "--type",
        "9",
    ];
    assert!(!try_run(&path, &unknown).0);
}
