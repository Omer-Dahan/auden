//! Projects (פרויקטים) and the income and expenses of each over a period. Amounts are in agorot.

use chrono::NaiveDate;

use crate::account::{Account, AccountType, Side};
use crate::journal::{EntryStatus, JournalEntry, JournalError};
use crate::report::Period;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("קוד פרויקט חייב להיות גדול מאפס")]
    ZeroCode,
    #[error("שם הפרויקט הוא שדה חובה")]
    EmptyName,
    #[error("הפרויקט {0} אינו פעיל")]
    Inactive(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub code: u32,
    pub name: String,
    pub active: bool,
}

impl Project {
    pub fn validate(&self) -> Result<(), ProjectError> {
        if self.code == 0 {
            return Err(ProjectError::ZeroCode);
        }
        if self.name.trim().is_empty() {
            return Err(ProjectError::EmptyName);
        }
        Ok(())
    }
}

/// An income or expense line that belongs to no project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnassignedLine {
    pub date: NaiveDate,
    pub reference: String,
    pub number: u32,
    pub account: u32,
    /// True for an income account, false for an expense account.
    pub income: bool,
    /// Negative for a reversal, such as a credit note.
    pub amount: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectReport {
    pub income: i64,
    pub expense: i64,
    /// Of the whole period, whatever project was asked for.
    pub unassigned: Vec<UnassignedLine>,
}

impl ProjectReport {
    pub fn net(&self) -> i64 {
        self.income - self.expense
    }
}

/// Sums the income and expense account lines of the open entries dated within the period.
/// Lines of other accounts, such as customers and VAT, are not part of a project's result.
pub fn project_report(
    code: u32,
    accounts: &[Account],
    entries: &[JournalEntry],
    period: Period,
) -> Result<ProjectReport, JournalError> {
    let mut report = ProjectReport::default();
    let open = entries.iter().filter(|entry| {
        entry.status == EntryStatus::Open && (period.from()..=period.to()).contains(&entry.date)
    });
    for entry in open {
        for line in &entry.lines {
            let kind = accounts
                .iter()
                .find(|account| account.code == line.account)
                .map(|account| account.kind);
            let (income, natural) = match kind {
                Some(AccountType::Income) => (true, Side::Credit),
                Some(AccountType::Expense) => (false, Side::Debit),
                _ => continue,
            };
            let amount = if line.side == natural {
                line.amount
            } else {
                -line.amount
            };
            match line.project {
                Some(project) if project == code => {
                    let total = if income {
                        &mut report.income
                    } else {
                        &mut report.expense
                    };
                    *total = total.checked_add(amount).ok_or(JournalError::Overflow)?;
                }
                Some(_) => {}
                None => report.unassigned.push(UnassignedLine {
                    date: entry.date,
                    reference: entry.reference.clone(),
                    number: entry.number,
                    account: line.account,
                    income,
                    amount,
                }),
            }
        }
    }
    Ok(report)
}
