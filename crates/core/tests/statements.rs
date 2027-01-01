use auden_core::account::{Account, AccountType, Side};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::report::Period;
use auden_core::statements::{balance_sheet, profit_and_loss};
use chrono::NaiveDate;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn account(code: u32, kind: AccountType, section: &str) -> Account {
    Account {
        code,
        name: format!("חשבון {code}"),
        side: kind.normal_side(),
        kind,
        sort_code: None,
        vat_code: None,
        report_section: section.to_owned(),
    }
}

fn chart() -> Vec<Account> {
    vec![
        account(1000, AccountType::Asset, "1"),
        account(2000, AccountType::Liability, "2"),
        account(3000, AccountType::Equity, "3"),
        account(4000, AccountType::Income, "4"),
        account(5000, AccountType::Expense, "5"),
        account(6000, AccountType::Expense, "6"),
    ]
}

/// An open entry moving `amount` agorot from the `credit` account to the `debit` account.
fn entry(on: NaiveDate, debit: u32, credit: u32, amount: i64) -> JournalEntry {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    JournalEntry {
        date: on,
        reference: "1".to_owned(),
        number: 1,
        description: String::new(),
        status: EntryStatus::Open,
        lines: vec![line(debit, Side::Debit), line(credit, Side::Credit)],
    }
}

fn ledger() -> Vec<JournalEntry> {
    let mut draft = entry(date(3, 5), 1000, 4000, 777);
    draft.status = EntryStatus::Draft;
    vec![
        entry(date(1, 1), 1000, 3000, 100_000),
        entry(date(2, 1), 1000, 4000, 5_000),
        entry(date(3, 1), 1000, 4000, 50_000),
        entry(date(3, 10), 5000, 2000, 20_000),
        entry(date(3, 31), 6000, 1000, 4_000),
        entry(date(4, 1), 1000, 4000, 9_999),
        draft,
    ]
}

#[test]
fn profit_and_loss_totals_the_period() {
    let period = Period::new(date(3, 1), date(3, 31)).unwrap();
    let report = profit_and_loss(&chart(), &ledger(), period).unwrap();

    let sections: Vec<(u8, i64)> = report
        .sections
        .iter()
        .map(|(number, section)| (*number, section.total))
        .collect();
    assert_eq!(sections, [(4, 50_000), (5, -20_000), (6, -4_000)]);
    assert_eq!(report.net, 26_000);
    assert!(report.unclassified.rows.is_empty());
}

#[test]
fn small_ledger_gives_a_balanced_sheet() {
    let report = balance_sheet(&chart(), &ledger(), date(3, 31)).unwrap();

    assert_eq!(report.assets.total, 151_000);
    assert_eq!(report.liabilities.total, 20_000);
    assert_eq!(report.equity.total, 100_000);
    assert_eq!(report.profit, 31_000);
    assert_eq!(report.liabilities_and_equity, 151_000);
    assert_eq!(report.gap, 0);
}

#[test]
fn unclassified_accounts_are_listed_and_the_gap_is_named() {
    let mut accounts = chart();
    accounts.push(account(9000, AccountType::Asset, ""));
    accounts.push(account(9100, AccountType::Expense, "99"));
    let mut entries = ledger();
    entries.push(entry(date(3, 15), 9000, 1000, 1_500));
    entries.push(entry(date(3, 16), 9100, 2000, 500));

    let sheet = balance_sheet(&accounts, &entries, date(3, 31)).unwrap();
    let listed: Vec<(u32, i64)> = sheet
        .unclassified
        .rows
        .iter()
        .map(|row| (row.code, row.amount))
        .collect();
    assert_eq!(listed, [(9000, 1_500), (9100, 500)]);
    assert_eq!(sheet.gap, -2_000);

    let period = Period::new(date(3, 1), date(3, 31)).unwrap();
    let pnl = profit_and_loss(&accounts, &entries, period).unwrap();
    assert_eq!(pnl.unclassified.total, 2_000);
    assert_eq!(pnl.net, 26_000);
}
