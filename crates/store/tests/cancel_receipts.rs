use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::DepositKind;
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::journal::JournalEntry;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    AdminError, Allocation, BankAccount, BookDb, BookSettings, BusinessDb, PaymentAccounts,
    ReceiptLineRef, StoreError,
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

const BANK: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 4455,
};

fn refs(receipt: u32, lines: &[u32]) -> Vec<ReceiptLineRef> {
    lines
        .iter()
        .map(|&line| ReceiptLineRef { receipt, line })
        .collect()
}

const USER: &str = "omer";
const REASON: &str = "נרשמה בטעות";

/// A proforma of the customer's, due 100.00, and a receipt of 100.00 that closes it.
fn book_with_closed_document() -> (TempDir, BookDb, i64, u32) {
    let (dir, book, customer) = new_book();
    set_receivable(&book);
    set_payment_accounts(&book);
    book.add_bank_account(BANK, 120).unwrap();
    book.add_issued(&DocumentContent {
        kind: DocumentKind::Proforma,
        date: date(1),
        due: None,
        customer,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "ייעוץ".to_owned(),
            quantity: 1_000,
            unit_price: 10_000,
            sort_code: None,
        }],
    })
    .unwrap();
    let total = book.open_documents(customer).unwrap()[0].balance;
    let allocation = Allocation {
        kind: DocumentKind::Proforma,
        number: 1,
        amount: total.min(10_000),
    };
    let number = book
        .add_receipt(&receipt(customer), &[allocation])
        .unwrap()
        .number;
    (dir, book, customer, number)
}

/// Every entry balances, and so every account nets to zero once all of them are cancelled.
fn assert_net_zero(book: &BookDb) {
    let mut accounts = std::collections::BTreeMap::new();
    for entry in entries(book) {
        entry.validate().unwrap();
        for line in entry.lines {
            let sign = if line.side == Side::Debit { 1 } else { -1 };
            *accounts.entry(line.account).or_insert(0) += sign * line.amount;
        }
    }
    assert!(accounts.values().all(|&sum| sum == 0), "{accounts:?}");
}

fn admin_error(result: Result<(), StoreError>) -> AdminError {
    match result.unwrap_err() {
        StoreError::Admin(err) => err,
        other => panic!("unexpected error: {other}"),
    }
}

#[test]
fn cancelling_a_receipt_reopens_its_documents() {
    let (_dir, book, customer, number) = book_with_closed_document();
    let due = |book: &BookDb| -> i64 {
        let open = book.open_documents(customer).unwrap();
        open.iter().map(|document| document.balance).sum()
    };
    let paid = due(&book);

    book.cancel_receipt(number, date(7), USER, REASON).unwrap();

    assert_eq!(due(&book), paid + 10_000);
    assert_eq!(book.customer_credit(customer).unwrap(), 0);
    let kept = book.receipt(number).unwrap();
    assert_eq!(kept.cancelled_on, Some(date(7)));
    assert_eq!((kept.total, kept.unallocated), (10_000, 0));
    assert_eq!(book.list_receipts(date(1), date(31)).unwrap(), [kept]);
    assert_eq!(
        book.audit_log().unwrap()[0].source,
        Some("קבלה 1".to_owned())
    );
    assert_eq!(entries(&book).len(), 2);
    assert_net_zero(&book);

    assert!(matches!(
        admin_error(book.cancel_receipt(number, date(7), USER, REASON)),
        AdminError::ReceiptCancelled(1)
    ));
    let next = book.add_receipt(&receipt(customer), &[]).unwrap();
    assert_eq!(next.number, number + 1);
}

#[test]
fn a_reason_is_required() {
    let (_dir, book, _, number) = book_with_closed_document();

    assert!(matches!(
        admin_error(book.cancel_receipt(number, date(7), USER, "  ")),
        AdminError::EmptyReason
    ));
    assert_eq!(book.receipt(number).unwrap().cancelled_on, None);
}

#[test]
fn a_deposited_receipt_waits_for_its_deposit_to_be_cancelled() {
    let (_dir, book, _, number) = book_with_closed_document();
    let add = || book.add_deposit(DepositKind::Cash, date(6), BANK, &refs(number, &[1, 5]));
    let deposit = add().unwrap();

    let err = admin_error(book.cancel_receipt(number, date(7), USER, REASON));
    assert_eq!(
        err.to_string(),
        "קבלה 1 כוללת כסף שהופקד בהפקדת מזומן 1, יש לבטל את ההפקדה לפני הקבלה"
    );
    assert_eq!(entries(&book).len(), 2);

    book.cancel_deposit(DepositKind::Cash, deposit.number, date(7), USER, REASON)
        .unwrap();
    let kept = book.deposit(DepositKind::Cash, deposit.number).unwrap();
    assert_eq!(kept.cancelled_on, Some(date(7)));
    assert_eq!(kept.lines, deposit.lines);
    assert!(matches!(
        admin_error(book.cancel_deposit(DepositKind::Cash, 1, date(7), USER, REASON)),
        AdminError::DepositCancelled(1)
    ));

    // The lines are back in the pool and the next deposit takes a new number.
    let again = add().unwrap();
    assert_eq!(again.number, 2);
    book.cancel_deposit(DepositKind::Cash, again.number, date(8), USER, REASON)
        .unwrap();
    book.cancel_receipt(number, date(8), USER, REASON).unwrap();
    assert!(book.cash_register(&Default::default()).unwrap().is_empty());
    assert_net_zero(&book);
}
