use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::cash_register::{LineId, RegisterError, RegisterFilter, RegisterLine};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::DepositKind;
use auden_core::journal::{JournalEntry, account_totals};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BankAccount, BookDb, BookSettings, BusinessDb, CashEdit, PaymentAccounts, ReceiptLineRef,
    StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

/// A company with one customer and the accounts 100 to 140, none of them in the settings.
fn new_book() -> (TempDir, BookDb, i64) {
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
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for code in [RECEIVABLE, 110, 120, 130, 140] {
        book.add_account(&Account {
            code,
            name: format!("חשבון {code}"),
            side: Side::Debit,
            kind: AccountType::Asset,
            sort_code: None,
            vat_code: None,
            report_section: String::new(),
        })
        .unwrap();
    }
    let customer = book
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
    (dir, book, customer)
}

fn set_receivable(book: &BookDb) {
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        ..book.settings().unwrap()
    })
    .unwrap();
}

fn set_payment_accounts(book: &BookDb) {
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(110),
        bank: Some(120),
        cheque: Some(130),
        card: Some(140),
    })
    .unwrap();
}

const BANK: BankAccount = BankAccount {
    bank: 10,
    branch: 800,
    number: 55,
};

/// Receipt 1 of March 10 (cash 30.00, cheque 45.00), receipt 2 of March 2 (transfer 20.00)
/// and on March 12 a deposit of the cheque.
fn filled_book() -> (TempDir, BookDb, i64) {
    let (dir, book, customer) = new_book();
    set_receivable(&book);
    set_payment_accounts(&book);
    book.add_bank_account(BANK, 120).unwrap();
    let cheque = Cheque {
        bank: 12,
        branch: 600,
        number: 100_234,
        due: date(10),
    };
    let pay = |method, amount| Payment { method, amount };
    for (day, payments) in [
        (
            10,
            vec![
                pay(PaymentMethod::Cash, 3000),
                pay(PaymentMethod::Cheque(cheque), 4500),
            ],
        ),
        (2, vec![pay(PaymentMethod::BankTransfer, 2000)]),
    ] {
        let content = ReceiptContent {
            date: date(day),
            customer,
            notes: String::new(),
            payments,
        };
        book.add_receipt(&content, &[]).unwrap();
    }
    let line = ReceiptLineRef {
        receipt: 1,
        line: 2,
    };
    book.add_deposit(DepositKind::Cheque, date(12), BANK, &[line])
        .unwrap();
    (dir, book, customer)
}

fn ids(lines: &[RegisterLine]) -> Vec<String> {
    lines.iter().map(|line| line.id.to_string()).collect()
}

fn id(text: &str) -> LineId {
    text.parse().unwrap()
}

fn journal(book: &BookDb) -> Vec<JournalEntry> {
    book.list_entries(date(1), date(31)).unwrap()
}

fn assert_balanced(book: &BookDb) {
    let entries = journal(book);
    for entry in &entries {
        entry.validate().unwrap();
    }
    let totals = account_totals(&entries).unwrap();
    let debit: i64 = totals.values().map(|t| t.debit).sum();
    let credit: i64 = totals.values().map(|t| t.credit).sum();
    assert_eq!(debit, credit);
}

fn balance(book: &BookDb, account: u32) -> i64 {
    account_totals(&journal(book))
        .unwrap()
        .get(&account)
        .map_or(0, |t| t.debit - t.credit)
}

#[test]
fn lists_receipt_and_deposit_lines_in_date_order() {
    let (_dir, book, _) = filled_book();

    let lines = book.cash_register(&RegisterFilter::default()).unwrap();

    assert_eq!(ids(&lines), ["R2-1", "R1-1", "R1-2", "D1-2"]);
}

#[test]
fn combines_filters_and_finds_a_cheque() {
    let (_dir, book, customer) = filled_book();

    let filter = RegisterFilter {
        method: Some("cheque".to_owned()),
        bank: Some(10),
        customer: Some(customer),
        min_amount: Some(4500),
        max_amount: Some(4500),
        from: Some(date(10)),
        to: Some(date(12)),
        ..RegisterFilter::default()
    };
    assert_eq!(ids(&book.cash_register(&filter).unwrap()), ["D1-2"]);

    let filter = RegisterFilter {
        cheque: Some(100_234),
        ..RegisterFilter::default()
    };
    assert_eq!(ids(&book.cash_register(&filter).unwrap()), ["R1-2", "D1-2"]);
}

#[test]
fn an_amount_edit_is_audited_and_keeps_the_journal_balanced() {
    let (_dir, book, _) = filled_book();

    let edit = CashEdit {
        date: Some(date(11)),
        reference: Some("A-7".to_owned()),
        amount: Some(3500),
        method: Some(PaymentMethod::CreditCard),
        ..CashEdit::default()
    };
    let line = book.edit_cash_line(id("R1-1"), &edit, "omer").unwrap();

    assert_eq!((line.date, line.amount), (date(11), 3500));
    assert_eq!(line.reference, "A-7");
    assert_eq!(book.receipt(1).unwrap().total, 8000);
    assert_balanced(&book);
    assert_eq!(balance(&book, 110), 0);
    assert_eq!(balance(&book, 140), 3500);
    assert_eq!(balance(&book, RECEIVABLE), -10_000);
    let audit = book.cash_audit_log().unwrap();
    let fields: Vec<&str> = audit.iter().map(|row| row.field.as_str()).collect();
    assert_eq!(fields, ["date", "reference", "amount", "method"]);
    assert!(
        audit
            .iter()
            .all(|r| r.user == "omer" && r.line_id == "R1-1")
    );
}

#[test]
fn moving_a_deposit_to_another_bank_moves_its_journal_line() {
    let (_dir, book, _) = filled_book();
    let other = BankAccount { bank: 20, ..BANK };
    book.add_bank_account(other, 140).unwrap();

    let edit = CashEdit {
        bank_account: Some(other),
        notes: Some("תוקן".to_owned()),
        ..CashEdit::default()
    };
    book.edit_cash_line(id("D1-2"), &edit, "omer").unwrap();

    assert_balanced(&book);
    assert_eq!(balance(&book, 140), 4500);
    assert_eq!(balance(&book, 120), 2000);
    assert_eq!(book.cash_audit_log().unwrap().len(), 2);
}

#[test]
fn a_refused_edit_changes_nothing() {
    let (_dir, book, _) = filled_book();
    let before = journal(&book);

    let amount = CashEdit {
        amount: Some(100),
        ..CashEdit::default()
    };
    let late = CashEdit {
        date: Some(date(20)),
        ..CashEdit::default()
    };
    for (edit, expected) in [
        (amount, RegisterError::Deposited),
        (late, RegisterError::AfterDeposit),
    ] {
        let err = book.edit_cash_line(id("R1-2"), &edit, "omer").unwrap_err();
        assert!(matches!(err, StoreError::Register(e) if e == expected));
    }

    assert_eq!(journal(&book), before);
    assert!(book.cash_audit_log().unwrap().is_empty());
}
