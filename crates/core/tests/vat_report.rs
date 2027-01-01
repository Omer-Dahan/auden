use std::process::Command;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::vat::{SortCode, VatClass, VatError, VatReport, vat_period, vat_report};
use auden_store::{BookDb, BookSettings, BusinessDb, ExpenseAccounts};
use chrono::NaiveDate;
use tempfile::TempDir;

const BUSINESS: &str = "514000009";
const BANK: u32 = 1100;
const VAT: u32 = 2000;
const SALES: u32 = 4000;
const EXPORT: u32 = 4100;
const PURCHASES: u32 = 5000;
const UNSORTED: u32 = 6000;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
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
        (UNSORTED, "שונות", AccountType::Expense, None),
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

fn report_for(book: &BookDb, month: Option<u32>) -> Result<VatReport, VatError> {
    let period = vat_period(2026, month).unwrap();
    vat_report(
        &book.list_accounts().unwrap(),
        &book.list_sort_codes().unwrap(),
        book.vat_accounts().unwrap(),
        &book.list_entries(period.from(), period.to()).unwrap(),
        period,
    )
}

#[test]
fn month_and_year_sum_sales_inputs_and_net() {
    let (_dir, book) = book();
    for posted in [
        sale("s1", date(3, 1), 100_000, 18_000),
        purchase("p1", date(3, 31), 40_000, 7_200),
        entry(
            "x1",
            date(3, 15),
            &[(BANK, Side::Debit, 5_000), (EXPORT, Side::Credit, 5_000)],
        ),
        sale("s2", date(4, 1), 1_000, 180),
    ] {
        book.post_entry(&posted).unwrap();
    }
    let mut draft = sale("d1", date(3, 2), 9_000, 1_620);
    draft.status = EntryStatus::Draft;
    book.post_entry(&draft).unwrap();

    let march = VatReport {
        taxable_sales: 100_000,
        output_vat: 18_000,
        exempt_sales: 5_000,
        inputs: 40_000,
        input_vat: 7_200,
        equipment_inputs: 0,
        equipment_input_vat: 0,
        net: 10_800,
    };
    assert_eq!(report_for(&book, Some(3)), Ok(march));
    let year = report_for(&book, None).unwrap();
    assert_eq!((year.taxable_sales, year.net), (101_000, 10_980));
}

#[test]
fn more_input_than_output_is_a_refund() {
    let (_dir, book) = book();
    book.post_entry(&purchase("p1", date(5, 3), 10_003, 1_801))
        .unwrap();
    let report = report_for(&book, Some(5)).unwrap();
    // 10003 * 18% = 1800.54
    assert_eq!((report.input_vat, report.net), (1_801, -1_801));
}

#[test]
fn unclassified_line_names_the_account_and_line() {
    let (_dir, book) = book();
    book.post_entry(&entry(
        "u1",
        date(3, 9),
        &[(BANK, Side::Credit, 500), (UNSORTED, Side::Debit, 500)],
    ))
    .unwrap();

    let error = report_for(&book, Some(3)).unwrap_err();
    assert!(matches!(
        error,
        VatError::Unclassified {
            line: 2,
            account: UNSORTED,
            ..
        }
    ));
    let message = error.to_string();
    assert!(message.contains("שורה 2") && message.contains("6000 שונות"));
}

#[test]
fn periods_cover_whole_months_and_years() {
    let february = vat_period(2028, Some(2)).unwrap();
    assert_eq!(february.to(), NaiveDate::from_ymd_opt(2028, 2, 29).unwrap());
    assert_eq!(vat_period(2026, None).unwrap().to(), date(12, 31));
    assert!(vat_period(2026, Some(13)).is_err());
}

#[test]
fn cli_prints_the_report() {
    let (dir, book) = book();
    book.post_entry(&sale("s1", date(3, 1), 100_000, 18_000))
        .unwrap();
    drop(book);

    // The binary belongs to another package, so it is run through cargo.
    let output = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "auden-cli", "--", "--db"])
        .arg(dir.path().join("auden.db"))
        .args(["--book", BUSINESS, "report", "vat"])
        .args(["--year", "2026", "--month", "3"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(text.contains("2026-03-01 עד 2026-03-31"), "{text}");
    assert!(text.contains("מע\"מ לתשלום: 180.00 ₪"), "{text}");
}
