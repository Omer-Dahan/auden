use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::card_match::{CardMatchError, CardState, LineId, card_state};
use auden_core::cash_register::{LineId as CashLineId, LineSource};
use auden_core::customer::{CardKind, Customer, WithholdingRate};
use auden_core::deposit::DepositKind;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::receipt::{Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    BankAccount, BookDb, BookSettings, BusinessDb, CashEdit, PaymentAccounts, ReceiptLineRef,
    StoreError,
};
use chrono::NaiveDate;
use tempfile::TempDir;

const RECEIVABLE: u32 = 100;
const CASH: u32 = 110;
const BANK_LEDGER: u32 = 120;
const OTHER_LEDGER: u32 = 130;
const CAPITAL: u32 = 900;

const BANK: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 4455,
};
const OTHER_BANK: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 7788,
};

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn number() -> BusinessNumber {
    "514000009".parse().unwrap()
}

fn new_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    let book = db.open_book(&number()).unwrap();
    for (code, kind) in [
        (RECEIVABLE, AccountType::Asset),
        (CASH, AccountType::Asset),
        (BANK_LEDGER, AccountType::Asset),
        (OTHER_LEDGER, AccountType::Asset),
        (CAPITAL, AccountType::Equity),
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
    (dir, book)
}

/// Posts an entry that moves `amount` to `debit` from `credit`, and returns its two lines.
fn post(
    book: &BookDb,
    on: NaiveDate,
    number: u32,
    (debit, credit): (u32, u32),
    amount: i64,
) -> [LineId; 2] {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    let entry = book
        .post_entry(&JournalEntry {
            date: on,
            reference: "77".to_owned(),
            number,
            description: String::new(),
            status: EntryStatus::Open,
            lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
        })
        .unwrap()
        .id;
    [LineId { entry, line: 1 }, LineId { entry, line: 2 }]
}

fn state(book: &BookDb, account: u32) -> CardState {
    let lines = book.card_lines(account).unwrap();
    let groups = book.card_matches(account).unwrap();
    card_state(account, &lines, &groups, date(2030, 12, 31)).unwrap()
}

/// The lines of the journal entry of a source record that touch `account`.
fn line_of(book: &BookDb, account: u32, reference: &str) -> LineId {
    book.connection()
        .query_row(
            "SELECT l.entry_id, l.line_no FROM journal_line l \
             JOIN journal_entry e ON e.id = l.entry_id \
             WHERE l.account = ?1 AND e.reference = ?2",
            (account, reference),
            |row| {
                Ok(LineId {
                    entry: row.get(0)?,
                    line: row.get(1)?,
                })
            },
        )
        .unwrap()
}

/// A book with one cash receipt of 10.00, whose entry credits the receivable account.
fn book_with_receipt() -> (TempDir, BookDb, u32) {
    let (dir, book) = new_book();
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        ..book.settings().unwrap()
    })
    .unwrap();
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(CASH),
        bank: Some(BANK_LEDGER),
        cheque: Some(CASH),
        card: Some(CASH),
    })
    .unwrap();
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
    let receipt = ReceiptContent {
        date: date(2026, 3, 5),
        customer,
        notes: String::new(),
        payments: vec![Payment {
            method: PaymentMethod::Cash,
            amount: 1_000,
        }],
    };
    let number = book.add_receipt(&receipt, &[]).unwrap().number;
    (dir, book, number)
}

#[test]
fn undoing_a_match_returns_the_card_to_the_same_state() {
    let (_dir, book) = new_book();
    let [invoice, _] = post(&book, date(2026, 3, 1), 1, (RECEIVABLE, CAPITAL), 500);
    let [_, payment] = post(&book, date(2026, 4, 1), 2, (CASH, RECEIVABLE), 500);
    let before = state(&book, RECEIVABLE);
    assert_eq!(before.unmatched.len(), 2);

    let id = book.match_card_lines(&[invoice, payment], "omer").unwrap();
    let matched = state(&book, RECEIVABLE);
    assert!(matched.unmatched.is_empty());
    assert_eq!(matched.groups, [id]);
    assert_eq!(matched.balance(), before.balance());

    book.unmatch_card_lines(id, "omer", "").unwrap();
    assert_eq!(state(&book, RECEIVABLE), before);

    let log = book.card_match_audit_log().unwrap();
    let actions: Vec<&str> = log.iter().map(|row| row.action.as_str()).collect();
    assert_eq!(actions, ["match", "unmatch"]);
    let lines = format!("{invoice} {payment}");
    for row in &log {
        assert_eq!((row.match_id, row.account), (id, RECEIVABLE));
        assert_eq!((row.user.as_str(), row.lines.as_str()), ("omer", &*lines));
    }
    assert!(
        book.connection()
            .execute("DELETE FROM card_match_audit", [])
            .is_err()
    );
    // The number of an undone match is not used again.
    assert!(book.match_card_lines(&[invoice, payment], "omer").unwrap() > id);
}

#[test]
fn a_refused_group_writes_nothing() {
    let (_dir, book) = new_book();
    let [invoice, other] = post(&book, date(2026, 3, 1), 1, (RECEIVABLE, CAPITAL), 500);
    let [_, short] = post(&book, date(2026, 3, 2), 2, (CASH, RECEIVABLE), 499);
    let refused = |lines: &[LineId]| book.match_card_lines(lines, "omer").unwrap_err();

    assert!(matches!(
        refused(&[invoice, short]),
        StoreError::CardMatch(CardMatchError::Unbalanced { .. })
    ));
    assert!(matches!(
        refused(&[invoice, other]),
        StoreError::CardMatch(CardMatchError::DifferentAccounts)
    ));
    let missing = LineId { entry: 99, line: 1 };
    assert!(matches!(
        refused(&[invoice, missing]),
        StoreError::CardLineNotFound(id) if id == missing
    ));
    assert!(matches!(
        book.match_card_lines(&[invoice, short], " "),
        Err(StoreError::CardMatchUser)
    ));
    assert!(matches!(
        book.unmatch_card_lines(1, "omer", ""),
        Err(StoreError::CardMatchNotFound(1))
    ));
    assert!(book.card_matches(RECEIVABLE).unwrap().is_empty());
    assert!(book.card_match_audit_log().unwrap().is_empty());
}

#[test]
fn a_matched_line_refuses_a_cash_edit_until_it_is_unmatched() {
    let (_dir, book, receipt) = book_with_receipt();
    let [charge, _] = post(&book, date(2026, 3, 1), 1, (RECEIVABLE, CAPITAL), 1_000);
    let paid = line_of(&book, RECEIVABLE, "קבלה");
    let id = book.match_card_lines(&[charge, paid], "omer").unwrap();
    let before = state(&book, RECEIVABLE);

    let cash = CashLineId {
        source: LineSource::Receipt,
        receipt,
        line: 1,
    };
    let amount = CashEdit {
        amount: Some(2_000),
        ..CashEdit::default()
    };
    let error = book.edit_cash_line(cash, &amount, "omer").unwrap_err();
    assert!(matches!(error, StoreError::CardMatched), "{error}");
    assert!(error.to_string().contains("מותאמת בכרטיס"), "{error}");
    assert_eq!(state(&book, RECEIVABLE), before);
    assert_eq!(
        book.receipt(receipt).unwrap().content.payments[0].amount,
        1_000
    );
    assert!(book.cash_audit_log().unwrap().is_empty());

    for sql in [
        "UPDATE journal_line SET amount = 7",
        "DELETE FROM journal_line",
    ] {
        let error = StoreError::from(book.connection().execute(sql, []).unwrap_err());
        assert!(matches!(error, StoreError::CardMatched), "{sql}: {error}");
    }

    // The date does not change which lines settle each other.
    let dated = CashEdit {
        date: Some(date(2026, 3, 6)),
        ..CashEdit::default()
    };
    book.edit_cash_line(cash, &dated, "omer").unwrap();

    book.unmatch_card_lines(id, "omer", "").unwrap();
    book.edit_cash_line(cash, &amount, "omer").unwrap();
}

#[test]
fn a_matched_deposit_line_keeps_its_bank_account() {
    let (_dir, book, receipt) = book_with_receipt();
    book.add_bank_account(BANK, BANK_LEDGER).unwrap();
    book.add_bank_account(OTHER_BANK, OTHER_LEDGER).unwrap();
    let line = ReceiptLineRef { receipt, line: 1 };
    book.add_deposit(DepositKind::Cash, date(2026, 3, 6), BANK, &[line])
        .unwrap();
    let deposited = line_of(&book, BANK_LEDGER, "הפקדת מזומן");
    let [_, drawn] = post(&book, date(2026, 3, 7), 1, (CAPITAL, BANK_LEDGER), 1_000);
    let id = book.match_card_lines(&[deposited, drawn], "omer").unwrap();

    let cash = CashLineId {
        source: LineSource::Deposit,
        receipt,
        line: 1,
    };
    let moved = CashEdit {
        bank_account: Some(OTHER_BANK),
        ..CashEdit::default()
    };
    let error = book.edit_cash_line(cash, &moved, "omer").unwrap_err();
    assert!(matches!(error, StoreError::CardMatched), "{error}");
    let saved = book.deposit(DepositKind::Cash, 1).unwrap();
    assert_eq!(saved.bank_account, BANK);

    book.unmatch_card_lines(id, "omer", "").unwrap();
    book.edit_cash_line(cash, &moved, "omer").unwrap();
}

#[test]
fn a_closed_year_allows_matching_and_demands_a_reason_to_undo() {
    let (_dir, book) = new_book();
    let [invoice, _] = post(&book, date(2026, 11, 1), 1, (RECEIVABLE, CAPITAL), 500);
    book.close_year(2026, CAPITAL).unwrap();
    let [_, payment] = post(&book, date(2027, 1, 10), 2, (CASH, RECEIVABLE), 500);

    let id = book.match_card_lines(&[invoice, payment], "omer").unwrap();
    assert!(matches!(
        book.unmatch_card_lines(id, "omer", "  "),
        Err(StoreError::CardUnmatchReason)
    ));
    assert_eq!(book.card_matches(RECEIVABLE).unwrap().len(), 1);
    book.unmatch_card_lines(id, "omer", "שויך לחשבונית אחרת")
        .unwrap();

    let log = book.card_match_audit_log().unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[1].reason, "שויך לחשבונית אחרת");
}

#[test]
fn a_book_of_the_previous_version_upgrades() {
    let (dir, book) = new_book();
    let [invoice, _] = post(&book, date(2026, 3, 1), 1, (RECEIVABLE, CAPITAL), 500);
    let [_, payment] = post(&book, date(2026, 4, 1), 2, (CASH, RECEIVABLE), 500);
    book.connection()
        .execute_batch(
            "DROP TRIGGER card_match_journal_line_update; \
             DROP TRIGGER card_match_journal_line_delete; \
             DROP TABLE card_match_line; \
             DROP TABLE card_match; \
             DROP TABLE card_match_audit; \
             DROP TABLE donation_report; \
             DROP TABLE receipt_donation; \
             ALTER TABLE book_settings DROP COLUMN institution_kind; \
             ALTER TABLE book_settings DROP COLUMN institution_tax_file; \
             ALTER TABLE book_settings DROP COLUMN section46_from; \
             ALTER TABLE book_settings DROP COLUMN donation_income_account; \
             ALTER TABLE register_code DROP COLUMN donation; \
             DROP TABLE allocation; \
             DROP TABLE allocation_attempt; \
             DROP TABLE allocation_threshold; \
             DROP TABLE expense_allocation; \
             ALTER TABLE document DROP COLUMN issued_at; \
             ALTER TABLE customer DROP COLUMN vat_dealer; \
             ALTER TABLE bank_statement_row DROP COLUMN intake_id; \
             DROP TABLE bank_intake; \
             ALTER TABLE bank_account DROP COLUMN opening_balance; \
             ALTER TABLE bank_account DROP COLUMN opening_date; \
             ALTER TABLE bank_match_audit DROP COLUMN reason; \
             ALTER TABLE bank_match_audit DROP COLUMN window_days; \
             ALTER TABLE journal_line DROP COLUMN value_date; \
             ALTER TABLE journal_line DROP COLUMN second_reference; \
             ALTER TABLE journal_line DROP COLUMN sort_code; \
             DELETE FROM schema_version WHERE version >= 48;",
        )
        .unwrap();
    assert_eq!(book.schema_version().unwrap(), 47);
    drop(book);

    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let book = db.open_book(&number()).unwrap();

    assert_eq!(book.schema_version().unwrap(), 56);
    book.match_card_lines(&[invoice, payment], "omer").unwrap();
}
