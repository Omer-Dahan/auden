use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::cheque::{ChequeError, ChequeStatus};
use auden_core::customer::{CardKind, Customer};
use auden_core::document::DocumentError;
use auden_core::expense::{ExpenseContent, ExpenseLine, ExpenseTarget};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BookDb, BookSettings, BusinessDb, ChequeSelector, ExpenseAccounts, PaymentAccounts, StoreError,
    SupplierPayment, WithholdingAccounts, WithholdingLine, WithholdingSide,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const CASH: u32 = 110;
const BANK: u32 = 120;
const WITHHELD_FROM_US: u32 = 130;
const PAYABLE: u32 = 200;
const WITHHELD_BY_US: u32 = 210;
const INPUT_VAT: u32 = 140;
const OFFICE: u32 = 600;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn card(book: &BookDb, name: &str, kind: CardKind, rate: &str) -> i64 {
    book.add_customer(&Customer {
        name: name.to_owned(),
        kind,
        tax_id: None,
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: rate.parse().unwrap(),
        active: true,
        vat_dealer: None,
    })
    .unwrap()
}

/// Every account is set except the two of withholding.
fn new_book() -> (TempDir, BookDb) {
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
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for code in [
        RECEIVABLE,
        CASH,
        BANK,
        WITHHELD_FROM_US,
        PAYABLE,
        WITHHELD_BY_US,
        INPUT_VAT,
        OFFICE,
    ] {
        let kind = match code {
            PAYABLE | WITHHELD_BY_US => AccountType::Liability,
            OFFICE => AccountType::Expense,
            _ => AccountType::Asset,
        };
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
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(CASH),
        bank: Some(BANK),
        ..PaymentAccounts::default()
    })
    .unwrap();
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(PAYABLE),
        input_vat: Some(INPUT_VAT),
    })
    .unwrap();
    (dir, book)
}

fn set_withholding_accounts(book: &BookDb) {
    book.save_withholding_accounts(&WithholdingAccounts {
        receivable: Some(WITHHELD_FROM_US),
        payable: Some(WITHHELD_BY_US),
    })
    .unwrap();
}

fn cash(customer: i64, amount: i64) -> ReceiptContent {
    ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount,
        }],
    }
}

fn journal_lines(book: &BookDb) -> Vec<(u32, Side, i64)> {
    let entry = book.list_entries(date(5), date(5)).unwrap().pop().unwrap();
    entry
        .lines
        .iter()
        .map(|l| (l.account, l.side, l.amount))
        .collect()
}

fn report(book: &BookDb, side: WithholdingSide) -> Vec<WithholdingLine> {
    book.withholding_report(side, date(1), date(31)).unwrap()
}

#[test]
fn a_receipt_settles_the_amount_before_the_customer_withheld() {
    let (_dir, book) = new_book();
    let customer = card(&book, "דנה", CardKind::Customer, "5");
    assert!(matches!(
        book.add_receipt(&cash(customer, 112_100), &[]),
        Err(StoreError::Document(DocumentError::MissingSetting(_)))
    ));
    set_withholding_accounts(&book);

    let receipt = book.add_receipt(&cash(customer, 112_100), &[]).unwrap();

    assert_eq!((receipt.total, receipt.withheld), (118_000, 5_900));
    assert_eq!(receipt.unallocated, 118_000);
    assert_eq!(
        journal_lines(&book),
        [
            (CASH, Side::Debit, 112_100),
            (WITHHELD_FROM_US, Side::Debit, 5_900),
            (RECEIVABLE, Side::Credit, 118_000),
        ]
    );
    assert_eq!(
        report(&book, WithholdingSide::Customers),
        [WithholdingLine {
            card: customer,
            name: "דנה".to_owned(),
            tax_id: None,
            payments: 1,
            gross: 118_000,
            withheld: 5_900,
        }]
    );
    assert!(report(&book, WithholdingSide::Suppliers).is_empty());

    book.cancel_receipt(receipt.number, date(6), "בודק", "טעות")
        .unwrap();
    assert!(report(&book, WithholdingSide::Customers).is_empty());
}

#[test]
fn a_supplier_cheque_is_written_net_of_the_withheld_tax() {
    let (_dir, book) = new_book();
    let supplier = card(&book, "ספק א", CardKind::Supplier, "30");
    book.add_expense_invoice(&ExpenseContent {
        supplier,
        supplier_number: "1".to_owned(),
        date: date(1),
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            description: "ציוד".to_owned(),
            target: ExpenseTarget::Account(OFFICE),
            amount: 30_000,
            vat_rate: 1_800,
            vat: 5_400,
        }],
    })
    .unwrap();
    let payment = SupplierPayment {
        supplier,
        date: date(5),
        amount: 35_400,
        bank: 12,
        branch: 600,
        cheque_number: 501,
        due: date(5),
    };
    assert!(matches!(
        book.pay_supplier(&payment),
        Err(StoreError::Document(DocumentError::MissingSetting(_)))
    ));
    set_withholding_accounts(&book);

    let paid = book.pay_supplier(&payment).unwrap();

    assert_eq!(paid.withheld, 10_620);
    assert!(book.open_invoices(supplier, date(5)).unwrap().is_empty());
    let cheques = book.cheque_report(date(1), date(31)).unwrap();
    assert_eq!(cheques.issued_total, 24_780);
    assert_eq!(
        journal_lines(&book),
        [
            (PAYABLE, Side::Debit, 35_400),
            (BANK, Side::Credit, 24_780),
            (WITHHELD_BY_US, Side::Credit, 10_620),
        ]
    );
    assert_eq!(
        report(&book, WithholdingSide::Suppliers),
        [WithholdingLine {
            card: supplier,
            name: "ספק א".to_owned(),
            tax_id: None,
            payments: 1,
            gross: 35_400,
            withheld: 10_620,
        }]
    );
    assert!(report(&book, WithholdingSide::Customers).is_empty());

    let selector = ChequeSelector {
        number: 501,
        ..ChequeSelector::default()
    };
    book.set_cheque_status(selector, ChequeStatus::Cancelled)
        .unwrap();
    assert!(report(&book, WithholdingSide::Suppliers).is_empty());
}

#[test]
fn a_full_rate_leaves_no_cheque_to_write() {
    let (_dir, book) = new_book();
    set_withholding_accounts(&book);
    let supplier = card(&book, "ספק ב", CardKind::Supplier, "100");
    book.add_expense_invoice(&ExpenseContent {
        supplier,
        supplier_number: "1".to_owned(),
        date: date(1),
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            description: "ציוד".to_owned(),
            target: ExpenseTarget::Account(OFFICE),
            amount: 100,
            vat_rate: 0,
            vat: 0,
        }],
    })
    .unwrap();

    let refused = book.pay_supplier(&SupplierPayment {
        supplier,
        date: date(5),
        amount: 100,
        bank: 12,
        branch: 600,
        cheque_number: 1,
        due: date(5),
    });

    assert!(matches!(
        refused,
        Err(StoreError::Cheque(ChequeError::NothingToPay))
    ));
}
