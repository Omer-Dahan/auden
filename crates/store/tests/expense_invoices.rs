use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::cheque::ChequeError;
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::expense::{ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget};
use auden_core::journal::{JournalEntry, JournalLine};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BusinessDb, ExpenseAccounts, PaymentAccounts, StoreError, SupplierPayment,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const PAYABLE: u32 = 200;
const INPUT_VAT: u32 = 210;
const BANK: u32 = 100;
const OFFICE: u32 = 600;
const FUEL: u32 = 610;
const FUEL_SORT: u32 = 30;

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
    for (code, kind, sort_code) in [
        (PAYABLE, AccountType::Liability, None),
        (INPUT_VAT, AccountType::Asset, None),
        (OFFICE, AccountType::Expense, None),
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

/// 100.00 of office supplies and 200.00 of fuel, both with 18% VAT.
fn invoice(supplier: i64, supplier_number: &str, day: u32) -> ExpenseContent {
    let line = |description: &str, target, amount, vat| ExpenseLine {
        description: description.to_owned(),
        target,
        amount,
        vat_rate: 1_800,
        vat,
    };
    ExpenseContent {
        supplier,
        supplier_number: supplier_number.to_owned(),
        date: date(day),
        due: None,
        scan_path: Some("scans/a.pdf".to_owned()),
        lines: vec![
            line("ציוד", ExpenseTarget::Account(OFFICE), 10_000, 1_800),
            line("דלק", ExpenseTarget::SortCode(FUEL_SORT), 20_000, 3_600),
        ],
    }
}

fn entries(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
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
fn an_invoice_posts_a_balanced_entry_with_input_vat() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);

    let saved = book
        .add_expense_invoice(&invoice(supplier, "A-17", 5))
        .unwrap();

    assert_eq!(saved.number, 1);
    assert_eq!(saved.totals.total, 35_400);
    assert_eq!(saved.content.due, Some(date(15)));
    assert_eq!(saved.accounts, [OFFICE, FUEL]);
    let entries = entries(&book);
    assert_eq!(entries.len(), 1);
    entries[0].validate().unwrap();
    assert_eq!(entries[0].reference, "חשבונית הוצאה");
    assert_eq!(
        entries[0].lines,
        [
            line(OFFICE, Side::Debit, 10_000),
            line(FUEL, Side::Debit, 20_000),
            line(INPUT_VAT, Side::Debit, 5_400),
            line(PAYABLE, Side::Credit, 35_400),
        ]
    );
    assert_eq!(
        book.list_expense_invoices(date(1), date(31)).unwrap(),
        [saved]
    );
}

#[test]
fn a_repeated_supplier_number_on_the_same_date_is_rejected() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    book.add_expense_invoice(&invoice(supplier, "A-17", 5))
        .unwrap();

    let err = book
        .add_expense_invoice(&invoice(supplier, " A-17 ", 5))
        .unwrap_err();

    assert_eq!(
        err.to_string(),
        "חשבונית ספק A-17 מתאריך 2026-03-05 כבר נקלטה כחשבונית הוצאה מספר 1"
    );
    assert_eq!(entries(&book).len(), 1);
    // Another date is another invoice, and the rejected one took no number.
    let next = book
        .add_expense_invoice(&invoice(supplier, "A-17", 6))
        .unwrap();
    assert_eq!(next.number, 2);
}

#[test]
fn a_supplier_balance_equals_its_open_invoices() {
    let (_dir, book, first) = new_book(VatStatus::Liable);
    let second = book.add_customer(&card("ספק ב", CardKind::Both)).unwrap();
    for (supplier, number, day) in [(first, "1", 3), (second, "1", 4), (first, "2", 7)] {
        book.add_expense_invoice(&invoice(supplier, number, day))
            .unwrap();
    }

    let balances = book.supplier_balances(date(31)).unwrap();

    assert_eq!(balances.len(), 2);
    for balance in &balances {
        let open: i64 = balance.invoices.iter().map(|i| i.totals.total).sum();
        assert_eq!(balance.balance, open);
    }
    assert_eq!(balances[0].balance, 70_800);
    assert_eq!(balances[1].balance, 35_400);
    let credited: i64 = entries(&book)
        .iter()
        .flat_map(|entry| &entry.lines)
        .filter(|line| line.account == PAYABLE)
        .map(|line| line.amount)
        .sum();
    assert_eq!(credited, 106_200);
    assert_eq!(book.supplier_balances(date(3)).unwrap()[0].balance, 35_400);
}

#[test]
fn a_rejected_invoice_stores_nothing() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    let customer = book
        .add_customer(&card("לקוח", CardKind::Customer))
        .unwrap();
    let mut wrong_vat = invoice(supplier, "1", 5);
    wrong_vat.lines[0].vat = 5_000;
    let mut not_an_expense = invoice(supplier, "1", 5);
    not_an_expense.lines[1].target = ExpenseTarget::Account(PAYABLE);

    for (content, expected) in [
        (
            invoice(customer, "1", 5),
            ExpenseError::NotASupplier(customer),
        ),
        (
            wrong_vat,
            ExpenseError::VatMismatch {
                given: 5_000,
                expected: 1_800,
            },
        ),
        (not_an_expense, ExpenseError::NotAnExpenseAccount(PAYABLE)),
    ] {
        let err = book.add_expense_invoice(&content).unwrap_err();
        assert!(matches!(err, StoreError::Expense(cause) if cause == expected));
    }
    assert!(entries(&book).is_empty());
    let saved = book
        .add_expense_invoice(&invoice(supplier, "1", 5))
        .unwrap();
    assert_eq!(saved.number, 1);
}

#[test]
fn an_exempt_dealer_charges_the_vat_to_the_expense() {
    let (_dir, book, supplier) = new_book(VatStatus::Exempt);

    book.add_expense_invoice(&invoice(supplier, "1", 5))
        .unwrap();

    assert_eq!(
        entries(&book)[0].lines,
        [
            line(OFFICE, Side::Debit, 11_800),
            line(FUEL, Side::Debit, 23_600),
            line(PAYABLE, Side::Credit, 35_400),
        ]
    );
}

fn cheque(supplier: i64, number: u64, amount: i64, day: u32) -> SupplierPayment {
    SupplierPayment {
        supplier,
        date: date(day),
        amount,
        bank: 12,
        branch: 600,
        cheque_number: number,
        due: date(day),
    }
}

fn add_bank_account(book: &BookDb) {
    book.add_account(&Account {
        code: BANK,
        name: "בנק".to_owned(),
        side: AccountType::Asset.normal_side(),
        kind: AccountType::Asset,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        bank: Some(BANK),
        ..PaymentAccounts::default()
    })
    .unwrap();
}

#[test]
fn a_supplier_payment_closes_the_invoice_and_posts_the_entry() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    add_bank_account(&book);
    let first = book
        .add_expense_invoice(&invoice(supplier, "1", 1))
        .unwrap();
    let second = book
        .add_expense_invoice(&invoice(supplier, "2", 2))
        .unwrap();

    let paid = book
        .pay_supplier(&cheque(supplier, 501, 40_000, 5))
        .unwrap();
    assert_eq!(
        paid.closed,
        [(first.number, 35_400), (second.number, 4_600)]
    );

    let entry = book.list_entries(date(5), date(5)).unwrap().pop().unwrap();
    assert_eq!(
        (entry.reference.as_str(), entry.number),
        ("תשלום לספק", paid.number)
    );
    let lines: Vec<_> = entry
        .lines
        .iter()
        .map(|l| (l.account, l.side, l.amount))
        .collect();
    assert_eq!(
        lines,
        [(PAYABLE, Side::Debit, 40_000), (BANK, Side::Credit, 40_000)]
    );

    let open = book.open_invoices(supplier, date(5)).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].number, open[0].open), (second.number, 30_800));
    let balances = book.supplier_balances(date(31)).unwrap();
    assert_eq!(balances[0].balance, 30_800);
    assert_eq!(balances[0].paid[&second.number], 4_600);
    assert_eq!(book.supplier_balances(date(4)).unwrap()[0].balance, 70_800);
    let report = book.cheque_report(date(1), date(31)).unwrap();
    assert_eq!(report.issued_total, 40_000);

    book.pay_supplier(&cheque(supplier, 502, 30_800, 6))
        .unwrap();
    assert!(book.supplier_balances(date(31)).unwrap().is_empty());
}

#[test]
fn a_refused_supplier_payment_stores_nothing() {
    let (_dir, book, supplier) = new_book(VatStatus::Liable);
    book.add_expense_invoice(&invoice(supplier, "1", 3))
        .unwrap();
    let refused = |payment: SupplierPayment| book.pay_supplier(&payment).unwrap_err();
    // No bank account yet.
    assert!(matches!(
        refused(cheque(supplier, 1, 100, 5)),
        StoreError::Document(_)
    ));
    add_bank_account(&book);
    for (payment, expected) in [
        (cheque(supplier, 1, 0, 5), ChequeError::NonPositivePayment),
        (cheque(supplier, 1, 100, 2), ChequeError::NothingOpen),
        (
            cheque(supplier, 1, 35_401, 5),
            ChequeError::OverPayment {
                amount: 35_401,
                open: 35_400,
            },
        ),
    ] {
        assert!(matches!(refused(payment), StoreError::Cheque(e) if e == expected));
    }
    assert_eq!(
        book.cheque_report(date(1), date(31)).unwrap().issued_total,
        0
    );
    book.pay_supplier(&cheque(supplier, 1, 100, 5)).unwrap();
    assert!(matches!(
        refused(cheque(supplier, 1, 100, 5)),
        StoreError::Cheque(ChequeError::DuplicateIssued(1))
    ));
}
