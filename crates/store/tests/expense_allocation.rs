//! The supplier's allocation number on an expense invoice, and the input VAT that lacks one.

use auden_core::account::{Account, AccountType};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::expense::{ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget, vat_on};
use auden_core::report::Period;
use auden_core::tax_allocation::ConfirmationNumber;
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BusinessDb, ExpenseAccounts, PaymentAccounts, StoreError, SupplierPayment,
    UnallocatedInputs,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const BANK: u32 = 100;
const CAPITAL: u32 = 150;
const PAYABLE: u32 = 200;
const INPUT_VAT: u32 = 210;
const OFFICE: u32 = 600;
const INPUTS_SORT: u32 = 30;
const OTHER_SORT: u32 = 90;
/// The threshold before VAT in force from June 2026.
const THRESHOLD: i64 = 500_000;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn year() -> Period {
    Period::new(date(1, 1), date(12, 31)).unwrap()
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
    for (code, class, vat_rate) in [
        (INPUTS_SORT, VatClass::Input, 1_800),
        (OTHER_SORT, VatClass::Outside, 0),
    ] {
        book.add_sort_code(&SortCode {
            code,
            name: format!("מיון {code}"),
            class,
            vat_rate,
        })
        .unwrap();
    }
    for (code, kind) in [
        (BANK, AccountType::Asset),
        (CAPITAL, AccountType::Equity),
        (PAYABLE, AccountType::Liability),
        (INPUT_VAT, AccountType::Asset),
        (OFFICE, AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: kind.normal_side(),
            kind,
            sort_code: Some(if code == OFFICE {
                INPUTS_SORT
            } else {
                OTHER_SORT
            }),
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
    book.save_payment_accounts(&PaymentAccounts {
        bank: Some(BANK),
        ..PaymentAccounts::default()
    })
    .unwrap();
    let supplier = book
        .add_customer(&Customer {
            name: "ספק א".to_owned(),
            kind: CardKind::Supplier,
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
        })
        .unwrap();
    (dir, book, supplier)
}

fn invoice(supplier: i64, supplier_number: &str, amount: i64, rate: u32) -> ExpenseContent {
    ExpenseContent {
        supplier,
        supplier_number: supplier_number.to_owned(),
        date: date(6, 10),
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            description: "ציוד".to_owned(),
            target: ExpenseTarget::Account(OFFICE),
            amount,
            vat_rate: rate,
            vat: vat_on(amount, rate).unwrap(),
        }],
    }
}

fn number(digits: &str) -> ConfirmationNumber {
    ConfirmationNumber::parse(digits).unwrap()
}

fn stored(book: &BookDb) -> Vec<Option<ConfirmationNumber>> {
    book.list_expense_invoices(date(1, 1), date(12, 31))
        .unwrap()
        .into_iter()
        .map(|i| i.allocation)
        .collect()
}

#[test]
fn a_number_is_saved_with_the_invoice_or_later_and_can_be_corrected() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let with = book
        .add_numbered_expense_invoice(
            &invoice(supplier, "1", 600_000, 1_800),
            Some(&number("123456789")),
        )
        .unwrap();
    let without = book
        .add_expense_invoice(&invoice(supplier, "2", 600_000, 1_800))
        .unwrap();
    assert_eq!(with.allocation, Some(number("123456789")));
    assert_eq!(without.allocation, None);

    book.set_expense_allocation(without.number, &number("222222222"))
        .unwrap();
    book.set_expense_allocation(with.number, &number("20260610000000123456"))
        .unwrap();

    assert_eq!(
        stored(&book),
        [
            Some(number("20260610000000123456")),
            Some(number("222222222"))
        ]
    );
    assert!(matches!(
        book.set_expense_allocation(99, &number("123456789")),
        Err(StoreError::Expense(ExpenseError::NotFound(99)))
    ));
}

#[test]
fn a_number_survives_payment_and_a_closed_year() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let first = book
        .add_numbered_expense_invoice(
            &invoice(supplier, "1", 600_000, 1_800),
            Some(&number("123456789")),
        )
        .unwrap();
    let late = book
        .add_expense_invoice(&invoice(supplier, "2", 600_000, 1_800))
        .unwrap();
    book.pay_supplier(&SupplierPayment {
        supplier,
        date: date(7, 1),
        amount: first.totals.total + late.totals.total,
        bank: 12,
        branch: 600,
        cheque_number: 1,
        due: date(7, 1),
    })
    .unwrap();
    assert_eq!(stored(&book), [Some(number("123456789")), None]);

    book.close_year(2026, CAPITAL).unwrap();
    book.set_expense_allocation(late.number, &number("987654321"))
        .unwrap();

    assert_eq!(
        stored(&book),
        [Some(number("123456789")), Some(number("987654321"))]
    );
}

#[test]
fn the_report_counts_exactly_the_invoices_that_lack_a_number() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let add = |supplier_number, amount, rate| {
        book.add_expense_invoice(&invoice(supplier, supplier_number, amount, rate))
            .unwrap()
    };
    let first = add("1", 600_000, 1_800);
    add("2", THRESHOLD + 1, 1_800);
    add("at the threshold", THRESHOLD, 1_800);
    add("no vat", 600_000, 0);
    let numbered = add("3", 700_000, 1_800);
    book.set_expense_allocation(numbered.number, &number("123456789"))
        .unwrap();

    assert_eq!(
        book.unallocated_inputs(year()).unwrap(),
        UnallocatedInputs {
            count: 2,
            vat: 108_000 + 90_000,
        }
    );
    let csv = book.vat_table(year()).unwrap().csv();
    assert!(csv.contains("בלי מספר הקצאה: 2 חשבוניות,,1980.00"), "{csv}");

    book.set_expense_allocation(first.number, &number("111111111"))
        .unwrap();
    assert_eq!(book.unallocated_inputs(year()).unwrap().count, 1);
    let before = Period::new(date(1, 1), date(6, 9)).unwrap();
    assert_eq!(book.unallocated_inputs(before).unwrap().count, 0);
}

#[test]
fn an_exempt_dealer_deducts_nothing_so_nothing_is_missing() {
    let (_dir, book, supplier) = new_book(VatStatus::Exempt);
    book.add_expense_invoice(&invoice(supplier, "1", 600_000, 1_800))
        .unwrap();

    assert_eq!(
        book.unallocated_inputs(year()).unwrap(),
        UnallocatedInputs::default()
    );
}
