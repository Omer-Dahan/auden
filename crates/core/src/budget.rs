//! Budget (תקציב) per account and month, set against what was actually posted. Amounts are in
//! agorot, counted in the direction in which the account normally grows.

use std::collections::BTreeMap;

use chrono::Datelike;

use crate::account::{Account, AccountType, Side};
use crate::journal::{EntryStatus, JournalEntry};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BudgetError {
    #[error("חודש חייב להיות בין 1 ל-12: {0}")]
    Month(u32),
    #[error("שנה לא תקינה: {0}")]
    Year(i32),
    #[error("טווח חודשים הפוך: {from} עד {to}")]
    Range { from: u32, to: u32 },
    #[error("סכום תקציב אינו יכול להיות שלילי")]
    Negative,
    #[error("סכום התקציב גדול מדי")]
    Overflow,
}

/// The budget of one account for one month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetAmount {
    pub account: u32,
    pub year: i32,
    pub month: u32,
    pub amount: i64,
}

impl BudgetAmount {
    pub fn validate(&self) -> Result<(), BudgetError> {
        check_year(self.year)?;
        check_month(self.month)?;
        if self.amount < 0 {
            return Err(BudgetError::Negative);
        }
        Ok(())
    }
}

fn check_year(year: i32) -> Result<(), BudgetError> {
    if !(1..=9999).contains(&year) {
        return Err(BudgetError::Year(year));
    }
    Ok(())
}

fn check_month(month: u32) -> Result<(), BudgetError> {
    if !(1..=12).contains(&month) {
        return Err(BudgetError::Month(month));
    }
    Ok(())
}

/// A year and a range of its months, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetPeriod {
    year: i32,
    from: u32,
    to: u32,
}

impl BudgetPeriod {
    pub fn new(year: i32, from: u32, to: u32) -> Result<Self, BudgetError> {
        check_year(year)?;
        check_month(from)?;
        check_month(to)?;
        if from > to {
            return Err(BudgetError::Range { from, to });
        }
        Ok(Self { year, from, to })
    }

    pub fn year(self) -> i32 {
        self.year
    }

    pub fn from(self) -> u32 {
        self.from
    }

    pub fn to(self) -> u32 {
        self.to
    }

    /// The same months a year earlier.
    pub fn previous_year(self) -> Self {
        Self {
            year: self.year - 1,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    pub budget: i64,
    pub actual: i64,
}

impl Figures {
    /// What is left of the budget, negative when it was exceeded.
    pub fn remaining(self) -> Result<i64, BudgetError> {
        self.budget
            .checked_sub(self.actual)
            .ok_or(BudgetError::Overflow)
    }

    /// The actual amount out of the budget in basis points, `None` without a budget.
    pub fn used(self) -> Option<i64> {
        if self.budget == 0 {
            return None;
        }
        let used = i128::from(self.actual) * 10_000 / i128::from(self.budget);
        i64::try_from(used).ok()
    }

    pub fn plus(self, other: Self) -> Result<Self, BudgetError> {
        Ok(Self {
            budget: add(self.budget, other.budget)?,
            actual: add(self.actual, other.actual)?,
        })
    }
}

fn add(sum: i64, value: i64) -> Result<i64, BudgetError> {
    sum.checked_add(value).ok_or(BudgetError::Overflow)
}

/// An account with its figures, one value or one per year or month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetRow<T> {
    pub code: u32,
    pub name: String,
    pub kind: AccountType,
    pub figures: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Comparison {
    pub current: Figures,
    pub previous: Figures,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monthly {
    /// Every month of the period, in order.
    pub months: Vec<(u32, Figures)>,
    pub total: Figures,
}

/// Budget and actual figures of every account by year and month.
struct Cells<'a> {
    budgets: BTreeMap<(u32, i32, u32), i64>,
    actuals: BTreeMap<(u32, i32, u32), i64>,
    accounts: &'a [Account],
}

impl<'a> Cells<'a> {
    fn new(
        accounts: &'a [Account],
        budgets: &[BudgetAmount],
        entries: &[JournalEntry],
    ) -> Result<Self, BudgetError> {
        let sides: BTreeMap<u32, Side> = accounts.iter().map(|a| (a.code, a.side)).collect();
        let mut actuals = BTreeMap::new();
        for entry in entries.iter().filter(|e| e.status == EntryStatus::Open) {
            for line in &entry.lines {
                let Some(&side) = sides.get(&line.account) else {
                    continue;
                };
                let amount = if line.side == side {
                    line.amount
                } else {
                    -line.amount
                };
                let key = (line.account, entry.date.year(), entry.date.month());
                let sum: &mut i64 = actuals.entry(key).or_default();
                *sum = add(*sum, amount)?;
            }
        }
        let budgets = budgets
            .iter()
            .map(|b| ((b.account, b.year, b.month), b.amount))
            .collect();
        Ok(Self {
            budgets,
            actuals,
            accounts,
        })
    }

    fn month(&self, account: u32, year: i32, month: u32) -> Figures {
        let key = (account, year, month);
        Figures {
            budget: self.budgets.get(&key).copied().unwrap_or_default(),
            actual: self.actuals.get(&key).copied().unwrap_or_default(),
        }
    }

    fn total(&self, account: u32, period: BudgetPeriod) -> Result<Figures, BudgetError> {
        (period.from..=period.to).try_fold(Figures::default(), |sum, month| {
            sum.plus(self.month(account, period.year, month))
        })
    }

    fn budgeted(&self, account: u32, period: BudgetPeriod) -> bool {
        (period.from..=period.to)
            .any(|month| self.budgets.contains_key(&(account, period.year, month)))
    }

    /// A row for each account that has a budget in any of the periods.
    fn rows<T>(
        &self,
        periods: &[BudgetPeriod],
        figures: impl Fn(u32) -> Result<T, BudgetError>,
    ) -> Result<Vec<BudgetRow<T>>, BudgetError> {
        self.accounts
            .iter()
            .filter(|a| periods.iter().any(|&p| self.budgeted(a.code, p)))
            .map(|account| {
                Ok(BudgetRow {
                    code: account.code,
                    name: account.name.clone(),
                    kind: account.kind,
                    figures: figures(account.code)?,
                })
            })
            .collect()
    }
}

/// Budget against actual over the period, for the accounts that have a budget in it.
pub fn budget_report(
    accounts: &[Account],
    budgets: &[BudgetAmount],
    entries: &[JournalEntry],
    period: BudgetPeriod,
) -> Result<Vec<BudgetRow<Figures>>, BudgetError> {
    let cells = Cells::new(accounts, budgets, entries)?;
    cells.rows(&[period], |code| cells.total(code, period))
}

/// The period next to the same months a year earlier, for the accounts that have a budget in
/// either. `budgets` and `entries` must cover both years.
pub fn comparative_budget(
    accounts: &[Account],
    budgets: &[BudgetAmount],
    entries: &[JournalEntry],
    period: BudgetPeriod,
) -> Result<Vec<BudgetRow<Comparison>>, BudgetError> {
    let cells = Cells::new(accounts, budgets, entries)?;
    let previous = period.previous_year();
    cells.rows(&[period, previous], |code| {
        Ok(Comparison {
            current: cells.total(code, period)?,
            previous: cells.total(code, previous)?,
        })
    })
}

/// Budget against actual month by month, for the accounts that have a budget in the period.
pub fn monthly_budget(
    accounts: &[Account],
    budgets: &[BudgetAmount],
    entries: &[JournalEntry],
    period: BudgetPeriod,
) -> Result<Vec<BudgetRow<Monthly>>, BudgetError> {
    let cells = Cells::new(accounts, budgets, entries)?;
    cells.rows(&[period], |code| {
        Ok(Monthly {
            months: (period.from..=period.to)
                .map(|month| (month, cells.month(code, period.year, month)))
                .collect(),
            total: cells.total(code, period)?,
        })
    })
}

/// Sums by account type, since income and expense do not add up to anything together.
pub fn totals_by_type(
    rows: impl IntoIterator<Item = (AccountType, Figures)>,
) -> Result<Vec<(AccountType, Figures)>, BudgetError> {
    let mut totals: Vec<(AccountType, Figures)> = Vec::new();
    for (kind, figures) in rows {
        match totals.iter_mut().find(|(found, _)| *found == kind) {
            Some((_, sum)) => *sum = sum.plus(figures)?,
            None => totals.push((kind, figures)),
        }
    }
    Ok(totals)
}
