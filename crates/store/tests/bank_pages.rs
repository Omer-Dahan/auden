use auden_core::account::{Account, AccountType};
use auden_core::bank::{BankError, StatementEntry};
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::deposit::DepositError;
use auden_store::{BankAccount, BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use tempfile::TempDir;

const LEDGER: u32 = 120;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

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
    book.add_account(&Account {
        code: LEDGER,
        name: "בנק".to_owned(),
        side: AccountType::Asset.normal_side(),
        kind: AccountType::Asset,
        sort_code: None,
        vat_code: None,
        report_section: String::new(),
    })
    .unwrap();
    book.open_bank_account(ACCOUNT, LEDGER, "עו\"ש").unwrap();
    (dir, book)
}

fn page(book: &BookDb) -> Vec<(NaiveDate, i64, i64, String, String)> {
    book.bank_page(ACCOUNT, date(1), date(31))
        .unwrap()
        .into_iter()
        .map(|row| {
            assert!(!row.matched);
            (
                row.value_date,
                row.debit,
                row.credit,
                row.reference,
                row.description,
            )
        })
        .collect()
}

#[test]
fn accounts_carry_the_bank_name_nickname_and_active_flag() {
    let (_dir, book) = new_book();
    let cards = book.list_bank_accounts().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].account, ACCOUNT);
    assert_eq!(cards[0].bank_name, "בנק הפועלים");
    assert_eq!(cards[0].nickname, "עו\"ש");
    assert_eq!(cards[0].ledger, LEDGER);
    assert!(cards[0].active);

    book.set_bank_account_active(ACCOUNT, false).unwrap();
    assert!(!book.list_bank_accounts().unwrap()[0].active);

    let unknown = BankAccount {
        bank: 999,
        ..ACCOUNT
    };
    assert!(matches!(
        book.open_bank_account(unknown, LEDGER, ""),
        Err(StoreError::Bank(BankError::UnknownBank(999)))
    ));
    assert!(matches!(
        book.open_bank_account(ACCOUNT, LEDGER, "אחר"),
        Err(StoreError::Deposit(DepositError::DuplicateBankAccount))
    ));
    assert_eq!(book.list_bank_accounts().unwrap()[0].nickname, "עו\"ש");
}

#[test]
fn import_counts_every_line_and_names_the_bad_ones() {
    let (_dir, book) = new_book();
    let csv = "\u{feff}תאריך,סכום,אסמכתא,תיאור\r\n\
               2026-03-09,-250.50,1001,עמלה\r\n\
               2026-03-32,10,1002,תאריך שגוי\r\n\
               \r\n\
               05/03/2026,1200,1003,\"העברה, לקוח\"\r\n\
               2026-03-07,abc,1004,סכום שגוי\r\n\
               2026-03-07,0,1005,אפס\r\n\
               2026-03-07,5\r\n\
               2026-03-07,8,1006,\"מרכאות פתוחות\r\n\
               2026-03-02,+40,1007,חברה בע\"מ\r\n";

    let report = book
        .import_statement(ACCOUNT, "page.csv", csv, "dana")
        .unwrap();

    assert_eq!(report.total, 8);
    assert_eq!(report.inserted, 3);
    assert_eq!(report.inserted + report.rejected.len(), report.total);
    let rejected: Vec<_> = report
        .rejected
        .iter()
        .map(|bad| (bad.line, bad.reason.clone()))
        .collect();
    assert_eq!(
        rejected,
        [
            (3, BankError::Date("2026-03-32".to_owned())),
            (6, BankError::Amount("abc".to_owned())),
            (7, BankError::ZeroAmount),
            (
                8,
                BankError::FieldCount {
                    expected: 4,
                    found: 2
                }
            ),
            (9, BankError::Quote),
        ]
    );
    let text = |value: &str| value.to_owned();
    assert_eq!(
        page(&book),
        [
            (date(2), 0, 4_000, text("1007"), text("חברה בע\"מ")),
            (date(5), 0, 120_000, text("1003"), text("העברה, לקוח")),
            (date(9), 25_050, 0, text("1001"), text("עמלה")),
        ]
    );
}

#[test]
fn a_manual_row_reads_back_in_date_order_within_the_period() {
    let (_dir, book) = new_book();
    book.import_statement(
        ACCOUNT,
        "page.csv",
        "amount,date\n10,2026-03-20\n20,2026-03-10\n",
        "dana",
    )
    .unwrap();
    book.add_statement_row(
        ACCOUNT,
        &StatementEntry {
            value_date: date(15),
            amount: -500,
            reference: "77".to_owned(),
            description: "משיכה".to_owned(),
        },
    )
    .unwrap();

    let days: Vec<_> = page(&book).into_iter().map(|row| row.0).collect();
    assert_eq!(days, [date(10), date(15), date(20)]);
    assert_eq!(
        book.bank_page(ACCOUNT, date(10), date(15)).unwrap().len(),
        2
    );
}

#[test]
fn a_file_without_the_columns_or_an_unknown_account_stores_nothing() {
    let (_dir, book) = new_book();
    assert!(matches!(
        book.import_statement(ACCOUNT, "page.csv", "תאריך,תיאור\n2026-03-01,x\n", "dana"),
        Err(StoreError::Bank(BankError::MissingColumn("סכום")))
    ));
    assert!(matches!(
        book.import_statement(ACCOUNT, "page.csv", "", "dana"),
        Err(StoreError::Bank(BankError::EmptyFile))
    ));
    let other = BankAccount {
        number: 1,
        ..ACCOUNT
    };
    assert!(matches!(
        book.import_statement(other, "page.csv", "תאריך,סכום\n2026-03-01,1\n", "dana"),
        Err(StoreError::Deposit(DepositError::UnknownBankAccount))
    ));
    assert!(page(&book).is_empty());
}
