use std::process::Command;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::vat::{
    Against, SortCode, VatClass, VatReport, compare_vat, vat_period, vat_report, vat_summary,
};
use auden_store::{BookDb, BookSettings, BusinessDb, ExpenseAccounts};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const BANK: u32 = 1100;
const VAT: u32 = 2000;
const SALES: u32 = 4000;
const EXPORT: u32 = 4100;
const PURCHASES: u32 = 5000;
const EQUIPMENT: u32 = 5100;

fn on(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn entry(reference: &str, on: NaiveDate, lines: &[(u32, Side, i64)]) -> JournalEntry {
    JournalEntry {
        date: on,
        reference: reference.to_owned(),
        number: 1,
        description: String::new(),
        status: EntryStatus::Open,
        lines: lines
            .iter()
            .map(|&(account, side, amount)| JournalLine {
                project: None,
                account,
                side,
                amount,
                value_date: None,
                second_reference: None,
                sort_code: None,
            })
            .collect(),
    }
}

fn sale(reference: &str, on: NaiveDate, net: i64, vat: i64) -> JournalEntry {
    entry(
        reference,
        on,
        &[
            (BANK, Side::Debit, net + vat),
            (SALES, Side::Credit, net),
            (VAT, Side::Credit, vat),
        ],
    )
}

fn purchase(reference: &str, on: NaiveDate, net: i64, vat: i64) -> JournalEntry {
    entry(
        reference,
        on,
        &[
            (PURCHASES, Side::Debit, net),
            (VAT, Side::Debit, vat),
            (BANK, Side::Credit, net + vat),
        ],
    )
}

fn book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = BUSINESS.parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, class, vat_rate) in [
        (100, VatClass::Outside, 0),
        (200, VatClass::TaxableSales, 1800),
        (210, VatClass::ExemptSales, 0),
        (300, VatClass::Input, 1800),
        (310, VatClass::EquipmentInput, 1800),
    ] {
        book.add_sort_code(&SortCode {
            code,
            name: format!("מיון {code}"),
            class,
            vat_rate,
        })
        .unwrap();
    }
    for (code, name, kind, sort_code) in [
        (BANK, "בנק", AccountType::Asset, Some(100)),
        (VAT, "מע\"מ", AccountType::Liability, Some(100)),
        (SALES, "הכנסות", AccountType::Income, Some(200)),
        (EXPORT, "יצוא", AccountType::Income, Some(210)),
        (PURCHASES, "קניות", AccountType::Expense, Some(300)),
        (EQUIPMENT, "ציוד", AccountType::Asset, Some(310)),
    ] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side: kind.normal_side(),
            kind,
            sort_code,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    // Sales and purchases record their VAT on one account.
    book.save_settings(&BookSettings {
        vat_rate: 1_800,
        receivable_account: None,
        vat_account: Some(VAT),
        income_account: None,
    })
    .unwrap();
    book.save_expense_accounts(&ExpenseAccounts {
        payable: None,
        input_vat: Some(VAT),
    })
    .unwrap();
    (dir, book)
}

fn equipment(reference: &str, when: NaiveDate, net: i64, vat: i64) -> JournalEntry {
    entry(
        reference,
        when,
        &[
            (EQUIPMENT, Side::Debit, net),
            (VAT, Side::Debit, vat),
            (BANK, Side::Credit, net + vat),
        ],
    )
}

/// March 2025, then January to April 2026.
fn filled_book() -> (TempDir, BookDb) {
    let (dir, book) = book();
    for posted in [
        sale("a1", on(2025, 3, 10), 200_000, 36_000),
        sale("b1", on(2026, 1, 5), 10_000, 1_800),
        purchase("b2", on(2026, 2, 5), 50_000, 9_000),
        sale("b3", on(2026, 2, 6), 20_000, 3_600),
        sale("c1", on(2026, 3, 1), 100_000, 18_000),
        purchase("c2", on(2026, 3, 2), 40_000, 7_200),
        equipment("c3", on(2026, 3, 3), 30_000, 5_400),
        entry(
            "c4",
            on(2026, 3, 4),
            &[(BANK, Side::Debit, 5_000), (EXPORT, Side::Credit, 5_000)],
        ),
        sale("d1", on(2026, 4, 1), 7_000, 1_260),
    ] {
        book.post_entry(&posted).unwrap();
    }
    (dir, book)
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(on(2025, 1, 1), on(2026, 12, 31)).unwrap()
}

fn month_report(book: &BookDb, year: i32, month: u32) -> VatReport {
    vat_report(
        &book.list_accounts().unwrap(),
        &book.list_sort_codes().unwrap(),
        book.vat_accounts().unwrap(),
        &entries(book),
        vat_period(year, Some(month)).unwrap(),
    )
    .unwrap()
}

fn columns(book: &BookDb, against: Against) -> Vec<(i64, i64, i64)> {
    let (year, month) = against.of(2026, 3).unwrap();
    compare_vat(
        &month_report(book, 2026, 3),
        &month_report(book, year, month),
    )
    .unwrap()
    .iter()
    .map(|c| (c.current, c.compared, c.difference))
    .collect()
}

#[test]
fn comparison_columns_keep_the_sign_of_each_difference() {
    let (_dir, book) = filled_book();
    // Taxable, exempt, inputs, equipment, VAT to pay, total sales.
    assert_eq!(
        columns(&book, Against::PreviousMonth),
        [
            (100_000, 20_000, 80_000),
            (5_000, 0, 5_000),
            (40_000, 50_000, -10_000),
            (30_000, 0, 30_000),
            (5_400, -5_400, 10_800),
            (105_000, 20_000, 85_000),
        ]
    );
    assert_eq!(
        columns(&book, Against::SameMonthLastYear),
        [
            (100_000, 200_000, -100_000),
            (5_000, 0, 5_000),
            (40_000, 0, 40_000),
            (30_000, 0, 30_000),
            (5_400, 36_000, -30_600),
            (105_000, 200_000, -95_000),
        ]
    );
}

#[test]
fn january_is_compared_against_last_december() {
    assert_eq!(Against::PreviousMonth.of(2026, 1), Ok((2025, 12)));
    assert_eq!(Against::SameMonthLastYear.of(2026, 1), Ok((2025, 1)));
    assert!(Against::PreviousMonth.of(2026, 13).is_err());
}

#[test]
fn cumulative_balance_is_the_sum_of_the_months_up_to_the_chosen_one() {
    let (_dir, book) = filled_book();
    let summary = vat_summary(
        &book.list_accounts().unwrap(),
        &book.list_sort_codes().unwrap(),
        book.vat_accounts().unwrap(),
        &entries(&book),
        2026,
        3,
    )
    .unwrap();

    let months: Vec<VatReport> = (1..=3).map(|m| month_report(&book, 2026, m)).collect();
    assert_eq!(
        summary.months,
        (1..).zip(months.clone()).collect::<Vec<_>>()
    );
    assert_eq!(summary.total.net, months.iter().map(|m| m.net).sum::<i64>());
    // 1800 - 5400 + 5400, without April or last year.
    assert_eq!(summary.total.net, 1_800);
    assert_eq!(summary.total.taxable_sales, 130_000);
    assert_eq!(summary.total.equipment_input_vat, 5_400);
}

fn run_cli(dir: &TempDir, args: &[&str]) -> String {
    // The binary belongs to another package, so it is run through cargo.
    let output = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.path().join("auden.db"))
        .args(["--book", BUSINESS, "report"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn cli_prints_both_reports() {
    let (dir, book) = filled_book();
    drop(book);

    let text = run_cli(
        &dir,
        &[
            "vat-comparative",
            "--year",
            "2026",
            "--month",
            "3",
            "--against",
            "last-year",
        ],
    );
    assert!(text.contains("2025-03-01 עד 2025-03-31"), "{text}");
    assert!(
        text.contains("הפרש | -1000.00 ₪ | +50.00 ₪ | +400.00 ₪"),
        "{text}"
    );

    let text = run_cli(&dir, &["vat-summary", "--year", "2026", "--month", "3"]);
    assert!(text.contains("2026-01-01 עד 2026-03-31"), "{text}");
    assert!(
        text.contains("מצטבר | 1300.00 ₪ | 234.00 ₪ | 162.00 ₪ | 54.00 ₪ | 18.00 ₪"),
        "{text}"
    );
}
