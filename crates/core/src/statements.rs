//! Financial statements from posted journal lines: profit and loss (רווח והפסד) and balance
//! sheet (מאזן), classified by the report section (סעיף דוח) of each account.
//!
//! Sections follow the group codes of the original software: 1 assets, 2 liabilities, 3 equity
//! and 4 to 7 profit and loss. An account with any other section is listed as unclassified.

use chrono::NaiveDate;

use crate::account::Account;
use crate::journal::{JournalEntry, JournalError, account_totals};
use crate::report::Period;

const ASSETS: u8 = 1;
const LIABILITIES: u8 = 2;
const EQUITY: u8 = 3;
const PROFIT_AND_LOSS: [u8; 4] = [4, 5, 6, 7];

/// The group of a report section, `None` when it is missing or unknown.
fn group(section: &str) -> Option<u8> {
    section
        .trim()
        .parse()
        .ok()
        .filter(|group| (ASSETS..=7).contains(group))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementRow {
    pub code: u32,
    pub name: String,
    pub amount: i64,
}

/// The accounts of one section and their sum.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    pub rows: Vec<StatementRow>,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfitAndLoss {
    /// Sections 4 to 7 that have accounts. Income is positive and expense negative.
    pub sections: Vec<(u8, Section)>,
    /// Net profit, negative for a loss. Unclassified accounts are not part of it.
    pub net: i64,
    /// Accounts without a report section, as debit minus credit.
    pub unclassified: Section,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceSheet {
    /// Debit minus credit.
    pub assets: Section,
    /// Credit minus debit, as is equity.
    pub liabilities: Section,
    pub equity: Section,
    /// Accumulated result of sections 4 to 7, not yet closed into equity.
    pub profit: i64,
    /// Accounts without a report section, as debit minus credit.
    pub unclassified: Section,
    /// Liabilities, equity and profit together.
    pub liabilities_and_equity: i64,
    /// Total assets less `liabilities_and_equity`, zero when the sheet balances.
    pub gap: i64,
}

/// Every account with its debit minus credit over the open entries dated `from` to `to`.
fn balances<'a>(
    accounts: &'a [Account],
    entries: &[JournalEntry],
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<(&'a Account, i64)>, JournalError> {
    let within: Vec<JournalEntry> = entries
        .iter()
        .filter(|entry| (from..=to).contains(&entry.date))
        .cloned()
        .collect();
    let sums = account_totals(&within)?;
    Ok(accounts
        .iter()
        .map(|account| {
            let totals = sums.get(&account.code).copied().unwrap_or_default();
            (account, totals.debit - totals.credit)
        })
        .collect())
}

fn add(sum: i64, value: i64) -> Result<i64, JournalError> {
    sum.checked_add(value).ok_or(JournalError::Overflow)
}

impl Section {
    fn push(&mut self, account: &Account, amount: i64) -> Result<(), JournalError> {
        self.total = add(self.total, amount)?;
        self.rows.push(StatementRow {
            code: account.code,
            name: account.name.clone(),
            amount,
        });
        Ok(())
    }
}

/// Movements within the period of the profit and loss accounts.
pub fn profit_and_loss(
    accounts: &[Account],
    entries: &[JournalEntry],
    period: Period,
) -> Result<ProfitAndLoss, JournalError> {
    let mut by_group = PROFIT_AND_LOSS.map(|group| (group, Section::default()));
    let mut unclassified = Section::default();
    let mut net = 0;
    for (account, balance) in balances(accounts, entries, period.from(), period.to())? {
        let Some(found) = group(&account.report_section) else {
            unclassified.push(account, balance)?;
            continue;
        };
        if let Some((_, section)) = by_group.iter_mut().find(|(group, _)| *group == found) {
            section.push(account, -balance)?;
            net = add(net, -balance)?;
        }
    }
    Ok(ProfitAndLoss {
        sections: by_group
            .into_iter()
            .filter(|(_, section)| !section.rows.is_empty())
            .collect(),
        net,
        unclassified,
    })
}

/// Balances of everything dated up to and including `to`.
pub fn balance_sheet(
    accounts: &[Account],
    entries: &[JournalEntry],
    to: NaiveDate,
) -> Result<BalanceSheet, JournalError> {
    let mut assets = Section::default();
    let mut liabilities = Section::default();
    let mut equity = Section::default();
    let mut unclassified = Section::default();
    let mut profit = 0;
    for (account, balance) in balances(accounts, entries, NaiveDate::MIN, to)? {
        match group(&account.report_section) {
            Some(ASSETS) => assets.push(account, balance)?,
            Some(LIABILITIES) => liabilities.push(account, -balance)?,
            Some(EQUITY) => equity.push(account, -balance)?,
            Some(_) => profit = add(profit, -balance)?,
            None => unclassified.push(account, balance)?,
        }
    }
    let liabilities_and_equity = add(add(liabilities.total, equity.total)?, profit)?;
    let gap = assets
        .total
        .checked_sub(liabilities_and_equity)
        .ok_or(JournalError::Overflow)?;
    Ok(BalanceSheet {
        assets,
        liabilities,
        equity,
        profit,
        unclassified,
        liabilities_and_equity,
        gap,
    })
}
