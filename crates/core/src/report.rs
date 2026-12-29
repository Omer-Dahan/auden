//! Reports over posted journal lines: account ledger (כרטסת) and trial balance (מאזן בוחן).
//!
//! A balance is debit minus credit, so a positive one is a debit balance. Drafts are ignored.

use chrono::NaiveDate;

use crate::account::{Account, Side};
use crate::journal::{EntryStatus, JournalEntry, JournalError, Totals, account_totals};
use crate::opening::{Balances, balance_totals};

/// A range of dates, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    from: NaiveDate,
    to: NaiveDate,
}

impl Period {
    pub fn new(from: NaiveDate, to: NaiveDate) -> Result<Self, JournalError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to });
        }
        Ok(Self { from, to })
    }

    pub fn from(self) -> NaiveDate {
        self.from
    }

    pub fn to(self) -> NaiveDate {
        self.to
    }

    fn contains(self, date: NaiveDate) -> bool {
        (self.from..=self.to).contains(&date)
    }
}

/// The side a balance is on, `None` when it is zero.
pub fn balance_side(balance: i64) -> Option<Side> {
    match balance.signum() {
        1 => Some(Side::Debit),
        -1 => Some(Side::Credit),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerLine {
    pub date: NaiveDate,
    pub reference: String,
    pub number: u32,
    pub description: String,
    pub side: Side,
    pub amount: i64,
    /// Running balance after this line.
    pub balance: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    /// Balance of everything dated before the period.
    pub opening: i64,
    pub lines: Vec<LedgerLine>,
    pub closing: i64,
}

/// The ledger of one account. `entries` must include those dated before the period, which make
/// up the opening balance. Lines of the same date keep the order of `entries`.
pub fn ledger(
    account: u32,
    entries: &[JournalEntry],
    period: Period,
) -> Result<Ledger, JournalError> {
    let mut posted: Vec<&JournalEntry> = entries
        .iter()
        .filter(|entry| entry.status == EntryStatus::Open && entry.date <= period.to)
        .collect();
    posted.sort_by_key(|entry| entry.date);

    let mut opening = 0_i64;
    let mut balance = 0_i64;
    let mut lines = Vec::new();
    for entry in posted {
        for line in entry.lines.iter().filter(|line| line.account == account) {
            let change = match line.side {
                Side::Debit => line.amount,
                Side::Credit => -line.amount,
            };
            balance = balance.checked_add(change).ok_or(JournalError::Overflow)?;
            if period.contains(entry.date) {
                lines.push(LedgerLine {
                    date: entry.date,
                    reference: entry.reference.clone(),
                    number: entry.number,
                    description: entry.description.clone(),
                    side: line.side,
                    amount: line.amount,
                    balance,
                });
            } else {
                opening = balance;
            }
        }
    }
    Ok(Ledger {
        opening,
        lines,
        closing: balance,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialRow {
    pub code: u32,
    pub name: String,
    pub totals: Totals,
    pub balance: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialBalance {
    pub rows: Vec<TrialRow>,
    /// Grand totals over all rows.
    pub totals: Totals,
}

/// Movements within the period for every account of the chart, idle ones included.
pub fn trial_balance(
    accounts: &[Account],
    entries: &[JournalEntry],
    period: Period,
) -> Result<TrialBalance, JournalError> {
    let within: Vec<JournalEntry> = entries
        .iter()
        .filter(|entry| period.contains(entry.date))
        .cloned()
        .collect();
    let sums = account_totals(&within)?;

    let mut grand = Totals::default();
    let mut rows = Vec::with_capacity(accounts.len());
    for account in accounts {
        let totals = sums.get(&account.code).copied().unwrap_or_default();
        let add = |sum: i64, value| sum.checked_add(value).ok_or(JournalError::Overflow);
        grand.debit = add(grand.debit, totals.debit)?;
        grand.credit = add(grand.credit, totals.credit)?;
        rows.push(TrialRow {
            code: account.code,
            name: account.name.clone(),
            totals,
            balance: totals.debit - totals.credit,
        });
    }
    Ok(TrialBalance {
        rows,
        totals: grand,
    })
}

/// The ledger of one account starting from the balance brought into the period, see
/// [`crate::opening::opening_balances`]. Earlier entries are already part of that balance.
pub fn ledger_from(
    account: u32,
    opening: &Balances,
    entries: &[JournalEntry],
    period: Period,
) -> Result<Ledger, JournalError> {
    let within: Vec<JournalEntry> = entries
        .iter()
        .filter(|entry| period.contains(entry.date))
        .cloned()
        .collect();
    let mut report = ledger(account, &within, period)?;
    let brought = opening.get(&account).copied().unwrap_or(0);
    let shift = |balance: i64| balance.checked_add(brought).ok_or(JournalError::Overflow);
    report.opening = brought;
    report.closing = shift(report.closing)?;
    for line in &mut report.lines {
        line.balance = shift(line.balance)?;
    }
    Ok(report)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedTrialBalance {
    /// Each row's balance includes its opening one.
    pub rows: Vec<(i64, TrialRow)>,
    /// Debit and credit sums of the opening balances.
    pub opening: Totals,
    /// Grand totals of the movements within the period.
    pub totals: Totals,
}

/// The trial balance with the opening balance of every account next to its movements.
pub fn opened_trial_balance(
    accounts: &[Account],
    opening: &Balances,
    entries: &[JournalEntry],
    period: Period,
) -> Result<OpenedTrialBalance, JournalError> {
    let movements = trial_balance(accounts, entries, period)?;
    let mut rows = Vec::with_capacity(movements.rows.len());
    for mut row in movements.rows {
        let brought = opening.get(&row.code).copied().unwrap_or(0);
        row.balance = row
            .balance
            .checked_add(brought)
            .ok_or(JournalError::Overflow)?;
        rows.push((brought, row));
    }
    Ok(OpenedTrialBalance {
        rows,
        opening: balance_totals(opening)?,
        totals: movements.totals,
    })
}
