use auden_core::account::{Account, AccountType};
use auden_core::bank::StatementEntry;
use auden_core::bank_recon::BookLineId;
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::cheque::{ChequeDirection, ChequeError, ChequeRecord, ChequeState, ChequeStatus};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::DepositKind;
use auden_core::expense::{ExpenseContent, ExpenseLine, ExpenseTarget};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BankAccount, BookDb, BookSettings, BusinessDb, ChequeKey, ChequeSelector, ExpenseAccounts,
    PaymentAccounts, ReceiptLineRef, StoreError, SupplierPayment,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const BANK: u32 = 120;
const CHEQUE_BOX: u32 = 130;
const PAYABLE: u32 = 200;
const OFFICE: u32 = 600;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 4455,
};

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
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
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

fn new_book(kind: BusinessType) -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number.clone(),
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    for (code, kind) in [
        (RECEIVABLE, AccountType::Asset),
        (BANK, AccountType::Asset),
        (CHEQUE_BOX, AccountType::Asset),
        (PAYABLE, AccountType::Liability),
        (OFFICE, AccountType::Expense),
    ] {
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
        cash: None,
        bank: Some(BANK),
        cheque: Some(CHEQUE_BOX),
        card: None,
    })
    .unwrap();
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(PAYABLE),
        input_vat: Some(RECEIVABLE),
    })
    .unwrap();
    book.open_bank_account(ACCOUNT, BANK, "").unwrap();
    (dir, book)
}

/// A receipt of a new customer with a cheque of 100.00 for each number, due April 10.
fn receive(book: &BookDb, name: &str, numbers: &[u64]) -> u32 {
    let customer = book.add_customer(&card(name, CardKind::Customer)).unwrap();
    let payments = numbers
        .iter()
        .map(|&number| Payment {
            method: PaymentMethod::Cheque(Cheque {
                bank: 10,
                branch: 800,
                number,
                due: date(4, 10),
            }),
            amount: 10_000,
        })
        .collect();
    let content = ReceiptContent {
        date: date(3, 5),
        customer,
        notes: String::new(),
        payments,
    };
    book.add_receipt(&content, &[]).unwrap().number
}

fn deposit(book: &BookDb, receipt: u32, line: u32) -> u32 {
    let lines = [ReceiptLineRef { receipt, line }];
    book.add_deposit(DepositKind::Cheque, date(3, 6), ACCOUNT, &lines)
        .unwrap()
        .number
}

/// Matches the bank line of the newest entry to a statement row of the same amount.
fn match_newest(book: &BookDb, amount: i64) {
    let entry = book
        .list_entries(date(1, 1), date(12, 31))
        .unwrap()
        .into_iter()
        .map(|entry| (entry.reference.clone(), entry.number))
        .next_back()
        .unwrap();
    let (id, line, day): (i64, u32, String) = book
        .connection()
        .query_row(
            "SELECT e.id, l.line_no, e.date FROM journal_entry e \
             JOIN journal_line l ON l.entry_id = e.id \
             WHERE e.reference = ?1 AND e.number = ?2 AND l.account = ?3",
            (entry.0, entry.1, BANK),
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let value_date = day.parse().unwrap();
    let row = book
        .add_statement_row(
            ACCOUNT,
            &StatementEntry {
                value_date,
                amount,
                reference: String::new(),
                description: String::new(),
            },
        )
        .unwrap();
    let book_line = BookLineId::Journal {
        entry: id,
        line: line.into(),
    };
    book.match_bank_line(ACCOUNT, book_line, row, 0, "dana")
        .unwrap();
}

fn pay(book: &BookDb, number: u64) {
    let supplier = book.add_customer(&card("ספק", CardKind::Supplier)).unwrap();
    book.add_expense_invoice(&ExpenseContent {
        supplier,
        supplier_number: "1".to_owned(),
        date: date(3, 1),
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            description: "ציוד".to_owned(),
            target: ExpenseTarget::Account(OFFICE),
            amount: 5_000,
            vat_rate: 0,
            vat: 0,
        }],
    })
    .unwrap();
    book.pay_supplier(&SupplierPayment {
        supplier,
        date: date(3, 7),
        amount: 5_000,
        bank: 12,
        branch: 600,
        cheque_number: number,
        due: date(3, 7),
    })
    .unwrap();
}

fn state(book: &BookDb, number: u64) -> ChequeState {
    let rows = book.cheques().unwrap();
    rows.iter()
        .find(|row| row.cheque.number == number)
        .unwrap()
        .state
}

fn numbered(number: u64) -> ChequeSelector {
    ChequeSelector {
        number,
        ..ChequeSelector::default()
    }
}

#[test]
fn a_received_cheque_is_open_then_deposited_then_paid() {
    let (_dir, book) = new_book(BusinessType::Company);
    let receipt = receive(&book, "דנה", &[1, 2]);
    assert_eq!(state(&book, 1), ChequeState::Open);

    let number = deposit(&book, receipt, 1);
    assert_eq!(state(&book, 1), ChequeState::Deposited);

    match_newest(&book, 10_000);
    assert_eq!(state(&book, 1), ChequeState::Paid);
    assert_eq!(state(&book, 2), ChequeState::Open);

    let matched = book.bank_matches().unwrap()[0].id;
    book.unmatch_bank_line(matched, "dana", "טעות").unwrap();
    assert_eq!(state(&book, 1), ChequeState::Deposited);

    book.cancel_deposit(DepositKind::Cheque, number, date(3, 8), "dana", "טעות")
        .unwrap();
    assert_eq!(state(&book, 1), ChequeState::Open);
}

#[test]
fn an_issued_cheque_is_open_until_its_payment_is_matched() {
    let (_dir, book) = new_book(BusinessType::Company);
    pay(&book, 501);
    assert_eq!(state(&book, 501), ChequeState::Open);

    match_newest(&book, -5_000);
    assert_eq!(state(&book, 501), ChequeState::Paid);
}

#[test]
fn a_returned_or_cancelled_cheque_shows_its_stored_status() {
    let (_dir, book) = new_book(BusinessType::Company);
    let receipt = receive(&book, "דנה", &[1]);
    deposit(&book, receipt, 1);
    match_newest(&book, 10_000);
    pay(&book, 501);

    book.set_cheque_status(numbered(1), ChequeStatus::Bounced)
        .unwrap();
    book.set_cheque_status(numbered(501), ChequeStatus::Cancelled)
        .unwrap();

    assert_eq!(state(&book, 1), ChequeState::Bounced);
    assert_eq!(state(&book, 501), ChequeState::Cancelled);
}

#[test]
fn a_single_entry_business_sees_a_deposited_cheque_as_deposited() {
    let (_dir, book) = new_book(BusinessType::Licensed);
    let receipt = receive(&book, "דנה", &[1]);
    deposit(&book, receipt, 1);

    assert_eq!(state(&book, 1), ChequeState::Deposited);
}

#[test]
fn identical_cheques_are_picked_by_key() {
    let (_dir, book) = new_book(BusinessType::Company);
    let first = receive(&book, "דנה", &[7]);
    let second = receive(&book, "יוסי", &[7]);
    let key = |receipt| ChequeKey::Received { receipt, line: 1 };
    assert!(matches!(
        book.set_cheque_due_date(numbered(7), date(5, 1), "omer"),
        Err(StoreError::Cheque(ChequeError::Ambiguous(7)))
    ));

    book.set_cheque_due_date(key(second), date(5, 1), "omer")
        .unwrap();
    book.set_cheque_status(key(first), ChequeStatus::Bounced)
        .unwrap();

    let rows: Vec<_> = book
        .cheques()
        .unwrap()
        .into_iter()
        .map(|row| (row.key, row.cheque.due, row.state))
        .collect();
    assert_eq!(
        rows,
        [
            (key(first), date(4, 10), ChequeState::Bounced),
            (key(second), date(5, 1), ChequeState::Open),
        ]
    );
    assert!(matches!(
        book.set_cheque_due_date(key(99), date(5, 1), "omer"),
        Err(StoreError::Cheque(ChequeError::UnknownCheque))
    ));
}

#[test]
fn only_the_due_date_changes_inside_a_closed_month() {
    let (_dir, book) = new_book(BusinessType::Company);
    let receipt = receive(&book, "דנה", &[1]);
    book.close_month(date(3, 1)).unwrap();

    book.set_cheque_due_date(numbered(1), date(5, 1), "omer")
        .unwrap();
    assert_eq!(book.cheques().unwrap()[0].cheque.due, date(5, 1));

    for change in [
        "amount = 1",
        "reference = 'x'",
        "due_date = '2026-06-01', amount = 1",
    ] {
        let sql = format!("UPDATE receipt_line SET {change} WHERE receipt_number = {receipt}");
        assert!(book.connection().execute(&sql, []).is_err(), "{change}");
    }
}

#[test]
fn a_deposited_cheque_is_not_waiting_to_be_deposited() {
    let (_dir, book) = new_book(BusinessType::Company);
    let receipt = receive(&book, "דנה", &[1, 2]);
    book.add_issued_cheque(&ChequeRecord {
        direction: ChequeDirection::Issued,
        bank: 12,
        branch: 600,
        number: 9,
        due: date(4, 10),
        amount: 700,
        party: "ספק".to_owned(),
        status: ChequeStatus::Active,
    })
    .unwrap();
    let waiting = || book.cheques_to_deposit(date(4, 1), date(4, 30)).unwrap();
    assert_eq!(waiting(), (2, 20_000));

    deposit(&book, receipt, 1);

    assert_eq!(waiting(), (1, 10_000));
}
