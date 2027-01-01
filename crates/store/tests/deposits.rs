use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::cheque::ChequeStatus;
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::{DepositError, DepositKind};
use auden_core::journal::{JournalEntry, JournalLine};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BankAccount, BookDb, BookSettings, BusinessDb, ChequeSelector, PaymentAccounts, ReceiptLineRef,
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

/// Cash twice, a transfer, a cheque and a card: 100.00 in all.
fn receipt(customer: i64) -> ReceiptContent {
    let cheque = Cheque {
        bank: 12,
        branch: 600,
        number: 100_234,
        due: date(30),
    };
    let payments = [
        (PaymentMethod::Cash, 1_000),
        (PaymentMethod::BankTransfer, 2_000),
        (PaymentMethod::Cheque(cheque), 3_000),
        (PaymentMethod::CreditCard, 3_500),
        (PaymentMethod::Cash, 500),
    ];
    ReceiptContent {
        date: date(5),
        customer,
        notes: String::new(),
        payments: payments
            .map(|(method, amount)| Payment { method, amount })
            .to_vec(),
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

const BANK: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 4455,
};

/// A book with one saved receipt. Its lines 1 and 5 are cash and line 3 is a cheque.
fn book_with_receipt() -> (TempDir, BookDb, u32) {
    let (dir, book, customer) = new_book();
    set_receivable(&book);
    set_payment_accounts(&book);
    book.add_bank_account(BANK, 120).unwrap();
    let number = book.add_receipt(&receipt(customer), &[]).unwrap().number;
    (dir, book, number)
}

fn refs(receipt: u32, lines: &[u32]) -> Vec<ReceiptLineRef> {
    lines
        .iter()
        .map(|&line| ReceiptLineRef { receipt, line })
        .collect()
}

fn deposit_error(result: Result<auden_store::Deposit, StoreError>) -> DepositError {
    match result.unwrap_err() {
        StoreError::Deposit(err) => err,
        other => panic!("unexpected error: {other}"),
    }
}

#[test]
fn the_total_is_the_sum_of_the_lines() {
    let (_dir, book, receipt) = book_with_receipt();

    let saved = book
        .add_deposit(DepositKind::Cash, date(6), BANK, &refs(receipt, &[1, 5]))
        .unwrap();

    let amounts: Vec<i64> = saved.lines.iter().map(|line| line.amount).collect();
    assert_eq!(amounts, [1_000, 500]);
    assert_eq!(saved.total, amounts.iter().sum::<i64>());
    assert_eq!(book.list_deposits(date(6), date(6)).unwrap(), [saved]);
}

#[test]
fn the_journal_entry_debits_the_bank_and_balances() {
    let (_dir, book, receipt) = book_with_receipt();

    let saved = book
        .add_deposit(DepositKind::Cheque, date(6), BANK, &refs(receipt, &[3]))
        .unwrap();

    let entry = entries(&book).pop().unwrap();
    entry.validate().unwrap();
    assert_eq!(entry.number, saved.number);
    assert_eq!(
        entry.lines,
        [
            line(120, Side::Debit, 3_000),
            line(130, Side::Credit, 3_000),
        ]
    );
}

#[test]
fn a_line_cannot_be_deposited_twice() {
    let (_dir, book, receipt) = book_with_receipt();
    let add =
        |lines: &[u32]| book.add_deposit(DepositKind::Cash, date(6), BANK, &refs(receipt, lines));
    let taken = |line| DepositError::AlreadyDeposited { receipt, line };

    assert_eq!(deposit_error(add(&[1, 1])), taken(1));
    assert_eq!(add(&[1]).unwrap().number, 1);
    assert_eq!(deposit_error(add(&[5, 1])), taken(1));

    assert_eq!(book.list_deposits(date(1), date(31)).unwrap().len(), 1);
    assert_eq!(entries(&book).len(), 2);
    assert_eq!(add(&[5]).unwrap().number, 2);
}

#[test]
fn each_type_is_numbered_on_its_own_and_takes_only_its_lines() {
    let (_dir, book, receipt) = book_with_receipt();
    let add = |kind, line| book.add_deposit(kind, date(6), BANK, &refs(receipt, &[line]));

    assert_eq!(
        deposit_error(add(DepositKind::Cash, 3)),
        DepositError::WrongKind { receipt, line: 3 }
    );
    assert_eq!(add(DepositKind::Cash, 1).unwrap().number, 1);
    assert_eq!(add(DepositKind::Cheque, 3).unwrap().number, 1);
}

/// The refused deposit stores no deposit and no entry, and the next one gets number 1.
fn assert_refused(book: &BookDb, kind: DepositKind, receipt: u32, line: u32, error: DepositError) {
    let before = entries(book);

    let result = book.add_deposit(kind, date(6), BANK, &refs(receipt, &[line]));

    assert_eq!(deposit_error(result), error);
    assert_eq!(book.list_deposits(date(1), date(31)).unwrap(), []);
    assert_eq!(entries(book), before);
}

fn next_number(book: &BookDb, kind: DepositKind) -> u32 {
    let customer = book.receipt(1).unwrap().content.customer;
    let fresh = book.add_receipt(&receipt(customer), &[]).unwrap().number;
    let line = match kind {
        DepositKind::Cash => 1,
        DepositKind::Cheque => 3,
    };
    book.add_deposit(kind, date(6), BANK, &refs(fresh, &[line]))
        .unwrap()
        .number
}

#[test]
fn a_cancelled_receipt_is_not_deposited() {
    let (_dir, book, receipt) = book_with_receipt();
    book.cancel_receipt(receipt, date(6), "omer", "טעות")
        .unwrap();

    for (kind, line) in [(DepositKind::Cash, 1), (DepositKind::Cheque, 3)] {
        let error = DepositError::CancelledReceipt(receipt);
        assert_refused(&book, kind, receipt, line, error);
    }
    assert_eq!(next_number(&book, DepositKind::Cash), 1);
}

#[test]
fn a_returned_or_cancelled_cheque_is_not_deposited() {
    let line = 3;
    for status in [ChequeStatus::Bounced, ChequeStatus::Cancelled] {
        let (_dir, book, receipt) = book_with_receipt();
        let error = match status {
            ChequeStatus::Bounced => DepositError::BouncedCheque { receipt, line },
            _ => DepositError::CancelledCheque { receipt, line },
        };
        let selector = ChequeSelector {
            number: 100_234,
            ..ChequeSelector::default()
        };
        book.set_cheque_status(selector, status).unwrap();

        assert_refused(&book, DepositKind::Cheque, receipt, line, error);
        assert_eq!(next_number(&book, DepositKind::Cheque), 1);
    }
}

#[test]
fn an_inactive_bank_account_takes_no_deposit() {
    let (_dir, book, receipt) = book_with_receipt();
    book.set_bank_account_active(BANK, false).unwrap();

    let error = DepositError::InactiveBankAccount;
    assert_refused(&book, DepositKind::Cash, receipt, 1, error);

    book.set_bank_account_active(BANK, true).unwrap();
    assert_eq!(next_number(&book, DepositKind::Cash), 1);
}

#[test]
fn a_line_is_deposited_again_after_its_deposit_is_cancelled() {
    let (_dir, book, receipt) = book_with_receipt();
    let add = || book.add_deposit(DepositKind::Cheque, date(6), BANK, &refs(receipt, &[3]));
    let first = add().unwrap().number;
    book.cancel_deposit(DepositKind::Cheque, first, date(6), "omer", "טעות")
        .unwrap();

    assert_eq!(add().unwrap().number, first + 1);
}

#[test]
fn the_cash_that_waits_is_what_no_live_deposit_took() {
    let (_dir, book, receipt) = book_with_receipt();
    let waiting = || -> Vec<ReceiptLineRef> {
        let lines = book.cash_to_deposit().unwrap();
        lines.into_iter().map(|line| line.source).collect()
    };
    assert_eq!(waiting(), refs(receipt, &[1, 5]));

    book.add_deposit(DepositKind::Cash, date(6), BANK, &refs(receipt, &[1]))
        .unwrap();
    assert_eq!(waiting(), refs(receipt, &[5]));
    assert!(!book.deposit_matched(DepositKind::Cash, 1).unwrap());

    book.cancel_deposit(DepositKind::Cash, 1, date(6), "omer", "טעות")
        .unwrap();
    assert_eq!(waiting(), refs(receipt, &[1, 5]));
}
