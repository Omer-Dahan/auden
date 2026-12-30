use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::expense::{ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget};
use auden_core::journal::JournalEntry;
use auden_core::report::{Period, trial_balance};
use auden_core::retainer::Retainer;
use auden_core::statements::profit_and_loss;
use auden_core::vat::{SortCode, VatClass, VatReport, vat_period, vat_report};
use auden_store::{BookDb, BookSettings, BusinessDb, CreditScope, ExpenseAccounts, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const PAYABLE: u32 = 200;
const INPUT_VAT: u32 = 210;
const OFFICE: u32 = 600;
const FUEL: u32 = 610;
const FUEL_SORT: u32 = 30;
const OUTSIDE_SORT: u32 = 99;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn card(name: &str, kind: CardKind) -> Customer {
    Customer {
        name: name.to_owned(),
        kind,
        tax_id: None,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 10,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

fn new_book(vat_status: VatStatus) -> (TempDir, BookDb, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    book.add_sort_code(&SortCode {
        code: FUEL_SORT,
        name: "דלק".to_owned(),
        class: VatClass::Input,
        vat_rate: 1_800,
    })
    .unwrap();
    book.add_sort_code(&SortCode {
        code: OUTSIDE_SORT,
        name: "לא בדוח".to_owned(),
        class: VatClass::Outside,
        vat_rate: 0,
    })
    .unwrap();
    for (code, kind, sort_code) in [
        (PAYABLE, AccountType::Liability, Some(OUTSIDE_SORT)),
        (INPUT_VAT, AccountType::Asset, Some(OUTSIDE_SORT)),
        (OFFICE, AccountType::Expense, Some(OUTSIDE_SORT)),
        (FUEL, AccountType::Expense, Some(FUEL_SORT)),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code,
            vat_code: None,
            report_section: section(kind),
        })
        .unwrap();
    }
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(PAYABLE),
        input_vat: Some(INPUT_VAT),
    })
    .unwrap();
    let supplier = book
        .add_customer(&card("ספק א", CardKind::Supplier))
        .unwrap();
    (dir, book, supplier)
}

const RECEIVABLE: u32 = 100;
const OUTPUT_VAT: u32 = 220;
const SALES: u32 = 500;
const EXEMPT: u32 = 510;
const EQUIPMENT: u32 = 620;

/// The P&L section of an income or expense account, and none for the rest.
fn section(kind: AccountType) -> String {
    match kind {
        AccountType::Income => "4".to_owned(),
        AccountType::Expense => "6".to_owned(),
        _ => String::new(),
    }
}

fn sort_code(book: &BookDb, code: u32, class: VatClass, vat_rate: u32) {
    book.add_sort_code(&SortCode {
        code,
        name: format!("מיון {code}"),
        class,
        vat_rate,
    })
    .unwrap();
}

fn account(book: &BookDb, code: u32, kind: AccountType, sort_code: u32) {
    book.add_account(&Account {
        code,
        name: format!("חשבון {code}"),
        side: kind.normal_side(),
        kind,
        sort_code: Some(sort_code),
        vat_code: None,
        report_section: section(kind),
    })
    .unwrap();
}

/// A liable book whose default income account is one of taxed sales.
fn sales_book() -> (TempDir, BookDb, i64) {
    let (dir, book, supplier) = new_book(VatStatus::Liable);
    sort_code(&book, 40, VatClass::TaxableSales, 1_800);
    sort_code(&book, 50, VatClass::EquipmentInput, 1_800);
    account(&book, RECEIVABLE, AccountType::Asset, OUTSIDE_SORT);
    account(&book, OUTPUT_VAT, AccountType::Liability, OUTSIDE_SORT);
    account(&book, SALES, AccountType::Income, 40);
    account(&book, EQUIPMENT, AccountType::Expense, 50);
    book.save_settings(&BookSettings {
        vat_rate: 1_800,
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(OUTPUT_VAT),
        income_account: Some(SALES),
    })
    .unwrap();
    (dir, book, supplier)
}

fn add_exempt_account(book: &BookDb) {
    sort_code(book, 60, VatClass::ExemptSales, 0);
    account(book, EXEMPT, AccountType::Income, 60);
}

fn retainer_without_vat(book: &BookDb) {
    let customer = book
        .add_customer(&card("לקוח", CardKind::Customer))
        .unwrap();
    book.add_retainer(&Retainer {
        customer,
        amount: 600_000,
        vat_applies: false,
        description: "ליווי חודשי".to_owned(),
        item: None,
        day: 10,
        from: date(1),
        to: None,
    })
    .unwrap();
}

fn expense(supplier: i64, lines: &[(u32, u32, i64)]) -> ExpenseContent {
    ExpenseContent {
        supplier,
        supplier_number: "A-1".to_owned(),
        date: date(5),
        due: None,
        scan_path: None,
        lines: lines
            .iter()
            .map(|&(account, vat_rate, vat)| ExpenseLine {
                description: "שורה".to_owned(),
                target: ExpenseTarget::Account(account),
                amount: 600_000,
                vat_rate,
                vat,
            })
            .collect(),
    }
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

fn march_vat(book: &BookDb) -> VatReport {
    vat_report(
        &book.list_accounts().unwrap(),
        &book.list_sort_codes().unwrap(),
        book.vat_accounts().unwrap(),
        &entries(book),
        vat_period(2026, Some(3)).unwrap(),
    )
    .unwrap()
}

/// The trial balance balances, and the P&L holds the same income and expenses.
fn assert_reports_agree(book: &BookDb, income: i64, expenses: i64) {
    let period = Period::new(date(1), date(31)).unwrap();
    let accounts = book.list_accounts().unwrap();
    let posted = entries(book);
    let trial = trial_balance(&accounts, &posted, period).unwrap();
    assert_eq!(trial.totals.debit, trial.totals.credit);
    let profit = profit_and_loss(&accounts, &posted, period).unwrap();
    assert_eq!(profit.net, income - expenses);
    let in_trial: i64 = trial
        .rows
        .iter()
        .filter(|row| [SALES, EXEMPT, FUEL, EQUIPMENT].contains(&row.code))
        .map(|row| row.totals.credit - row.totals.debit)
        .sum();
    assert_eq!(in_trial, profit.net);
}

#[test]
fn a_retainer_without_vat_reports_no_output_vat() {
    let (_dir, book, _) = sales_book();
    add_exempt_account(&book);
    retainer_without_vat(&book);

    let invoice = book.run_retainers(2026, 3).unwrap().remove(0);

    let report = march_vat(&book);
    assert_eq!(
        (report.taxable_sales, report.output_vat, report.exempt_sales),
        (0, 0, 600_000)
    );
    assert_reports_agree(&book, 600_000, 0);

    book.add_credit_note(&invoice, date(20), CreditScope::Lines(&[1]))
        .unwrap();
    assert_eq!(march_vat(&book), VatReport::default());
}

#[test]
fn a_retainer_without_vat_needs_an_account_outside_vat() {
    let (_dir, book, _) = sales_book();
    retainer_without_vat(&book);

    assert!(matches!(
        book.run_retainers(2026, 3),
        Err(StoreError::Document(_))
    ));
    assert!(entries(&book).is_empty());
}

#[test]
fn an_expense_without_vat_reports_no_input_vat() {
    let (_dir, book, supplier) = sales_book();

    book.add_expense_invoice(&expense(supplier, &[(FUEL, 0, 0)]))
        .unwrap();

    let report = march_vat(&book);
    assert_eq!((report.inputs, report.input_vat), (600_000, 0));
    assert_reports_agree(&book, 0, 600_000);
}

#[test]
fn a_rate_other_than_the_sort_code_is_reported_as_recorded() {
    let (_dir, book, supplier) = sales_book();

    book.add_expense_invoice(&expense(supplier, &[(FUEL, 1_700, 102_000)]))
        .unwrap();

    let report = march_vat(&book);
    assert_eq!((report.inputs, report.input_vat), (600_000, 102_000));
    assert_eq!(report.net, -102_000);
    assert_reports_agree(&book, 0, 600_000);
}

#[test]
fn inputs_and_equipment_split_the_vat_or_are_refused() {
    let (_dir, book, supplier) = sales_book();

    let mixed = expense(supplier, &[(FUEL, 0, 0), (EQUIPMENT, 1_800, 108_000)]);
    assert!(matches!(
        book.add_expense_invoice(&mixed),
        Err(StoreError::Expense(ExpenseError::VatSplit { .. }))
    ));
    assert!(entries(&book).is_empty());

    let honest = expense(
        supplier,
        &[(FUEL, 1_800, 108_000), (EQUIPMENT, 1_800, 108_000)],
    );
    book.add_expense_invoice(&honest).unwrap();
    let report = march_vat(&book);
    assert_eq!(
        (report.input_vat, report.equipment_input_vat),
        (108_000, 108_000)
    );
}
