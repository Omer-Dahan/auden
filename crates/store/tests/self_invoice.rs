use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::expense::ExpenseError;
use auden_core::journal::{JournalEntry, JournalLine};
use auden_core::vat::{SortCode, VatClass, VatReport, vat_period, vat_report};
use auden_store::{
    BookDb, BusinessDb, ExpenseAccounts, ImportDeclaration, SelfInvoice, StoreError,
};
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
            report_section: String::new(),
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

fn self_invoice(supplier: i64) -> SelfInvoice {
    SelfInvoice {
        supplier,
        date: date(5),
        amount: 100_000,
        account: FUEL,
    }
}

fn declaration(supplier: i64, customs_number: &str) -> ImportDeclaration {
    ImportDeclaration {
        customs_number: customs_number.to_owned(),
        date: date(6),
        supplier,
        account: FUEL,
        goods: 200_000,
        vat: 45_000,
        expenses: 50_000,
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

fn line(account: u32, side: Side, amount: i64) -> JournalLine {
    JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }
}

#[test]
fn both_post_a_balanced_entry_with_input_vat() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);

    let own = book.add_self_invoice(&self_invoice(supplier)).unwrap();
    let import = book
        .add_import_declaration(&declaration(supplier, "IL-1"))
        .unwrap();

    assert_eq!((own.vat, own.total), (18_000, 118_000));
    assert_eq!((import.vat, import.total), (45_000, 295_000));
    let posted = entries(&book);
    assert_eq!(posted.len(), 2);
    for (entry, (net, vat)) in posted.iter().zip([(100_000, 18_000), (250_000, 45_000)]) {
        entry.validate().unwrap();
        assert_eq!(
            entry.lines,
            [
                line(FUEL, Side::Debit, net),
                line(INPUT_VAT, Side::Debit, vat),
                line(PAYABLE, Side::Credit, net + vat),
            ]
        );
    }
    let balances = book.supplier_balances(date(31)).unwrap();
    assert_eq!(balances[0].balance, 413_000);
    assert_eq!(balances[0].purchases, [own, import]);
}

#[test]
fn numbers_run_per_type_and_never_repeat() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);

    let mut own = Vec::new();
    let mut imports = Vec::new();
    for customs_number in ["IL-1", "IL-2", "IL-3"] {
        own.push(
            book.add_self_invoice(&self_invoice(supplier))
                .unwrap()
                .number,
        );
        let import = declaration(supplier, customs_number);
        imports.push(book.add_import_declaration(&import).unwrap().number);
    }

    assert_eq!(own, [1, 2, 3]);
    assert_eq!(imports, [1, 2, 3]);
    let repeated = book.add_import_declaration(&declaration(supplier, " IL-2 "));
    assert!(matches!(
        repeated,
        Err(StoreError::Expense(ExpenseError::DuplicateCustomsNumber {
            existing: 2,
            ..
        }))
    ));
    // A refused document takes no number.
    let next = book
        .add_import_declaration(&declaration(supplier, "IL-4"))
        .unwrap();
    assert_eq!(next.number, 4);
}

#[test]
fn both_appear_in_the_input_column_of_the_vat_report() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);

    book.add_self_invoice(&self_invoice(supplier)).unwrap();
    let report = march_vat(&book);
    assert_eq!((report.inputs, report.input_vat), (100_000, 18_000));

    book.add_import_declaration(&declaration(supplier, "IL-1"))
        .unwrap();
    let report = march_vat(&book);
    assert_eq!((report.inputs, report.input_vat), (350_000, 63_000));
}

#[test]
fn a_document_the_vat_report_would_misstate_is_refused() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);

    let mut outside = self_invoice(supplier);
    outside.account = OFFICE;
    assert!(matches!(
        book.add_self_invoice(&outside),
        Err(StoreError::Expense(ExpenseError::NotAnInputAccount(OFFICE)))
    ));
    let mut wrong_vat = declaration(supplier, "IL-1");
    wrong_vat.vat = 10_000;
    assert!(matches!(
        book.add_import_declaration(&wrong_vat),
        Err(StoreError::Expense(ExpenseError::VatMismatch { .. }))
    ));
    assert!(entries(&book).is_empty());
}
