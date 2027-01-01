use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::{Period, ledger_from};
use auden_store::{BookDb, BusinessDb};
use chrono::NaiveDate;
use tempfile::TempDir;

const CASH: u32 = 1000;
const CAPITAL: u32 = 3000;
const SALES: u32 = 4000;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn book() -> (TempDir, BookDb) {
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
    for (code, kind) in [
        (CASH, AccountType::Asset),
        (CAPITAL, AccountType::Equity),
        (SALES, AccountType::Income),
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

fn post(book: &BookDb, on: NaiveDate, debit: u32, credit: u32, amount: i64, draft: bool) -> i64 {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    let entry = JournalEntry {
        date: on,
        reference: format!("R{amount}"),
        number: 1,
        description: "תנועה".to_owned(),
        status: if draft {
            EntryStatus::Draft
        } else {
            EntryStatus::Open
        },
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    };
    book.post_entry(&entry).unwrap().id
}

#[test]
fn ledger_lines_carry_their_entry_and_leave_drafts_out() {
    let (_dir, book) = book();
    book.set_opening(2025, CASH, Side::Debit, 5_000).unwrap();
    book.set_opening(2025, CAPITAL, Side::Credit, 5_000)
        .unwrap();
    // Posted out of date order, so that ids do not follow the lines.
    let march = post(&book, date(2025, 3, 1), CASH, SALES, 300, false);
    let january = post(&book, date(2025, 1, 5), CASH, CAPITAL, 200, false);
    let same_day = post(&book, date(2025, 3, 1), SALES, CASH, 100, false);
    post(&book, date(2025, 3, 2), CASH, SALES, 700, true);
    post(&book, date(2025, 8, 1), CASH, SALES, 900, true);

    let period = Period::new(date(2025, 1, 1), date(2025, 6, 30)).unwrap();
    let entries = book.list_entries(NaiveDate::MIN, period.to()).unwrap();
    let trial = book.opened_trial_balance(period).unwrap();
    for (account, ids, drafts) in [
        (CASH, vec![january, march, same_day], 1),
        (CAPITAL, vec![january], 0),
        (SALES, vec![march, same_day], 1),
    ] {
        let ledger = book.ledger(account, period).unwrap();
        let (brought, row) = trial.rows.iter().find(|(_, r)| r.code == account).unwrap();

        let carried: Vec<_> = ledger.lines.iter().map(|line| line.entry_id).collect();
        assert_eq!(carried, ids.into_iter().map(Some).collect::<Vec<_>>());
        assert_eq!(ledger.drafts, drafts);

        let opening = [(account, *brought)].into();
        let mut plain = ledger.clone();
        plain.lines.iter_mut().for_each(|line| line.entry_id = None);
        assert_eq!(
            plain,
            ledger_from(account, &opening, &entries, period).unwrap()
        );

        let movement: i64 = ledger
            .lines
            .iter()
            .map(|line| match line.side {
                Side::Debit => line.amount,
                Side::Credit => -line.amount,
            })
            .sum();
        assert_eq!(ledger.opening, *brought);
        assert_eq!(ledger.opening + movement, row.balance);
        assert_eq!(ledger.closing, row.balance);
    }

    // Captured from the export before the lines carried ids.
    let expected = "\u{feff}\
         חשבון,שם החשבון,תאריך,אסמכתא,מספר,תיאור,חובה,זכות,יתרה,צד היתרה,מתאריך,עד תאריך\r\n\
         1000,חשבון 1000,,,,יתרת פתיחה,,,50.00,חובה,2025-01-01,2025-06-30\r\n\
         1000,חשבון 1000,2025-01-05,R200,1,תנועה,2.00,,52.00,חובה,2025-01-01,2025-06-30\r\n\
         1000,חשבון 1000,2025-03-01,R300,1,תנועה,3.00,,55.00,חובה,2025-01-01,2025-06-30\r\n\
         1000,חשבון 1000,2025-03-01,R100,1,תנועה,,1.00,54.00,חובה,2025-01-01,2025-06-30\r\n\
         1000,חשבון 1000,,,,יתרת סגירה,,,54.00,חובה,2025-01-01,2025-06-30\r\n\
         ";
    assert_eq!(book.ledger_csv(CASH, period).unwrap(), expected);
}
