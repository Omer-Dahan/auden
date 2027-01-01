//! Journal entries (פקודות יומן) and the double-entry rules they must satisfy.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::NaiveDate;

use crate::account::Side;
use crate::money::MAX_AMOUNT;
use crate::money::format_agorot;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum JournalError {
    #[error("אסמכתא היא שדה חובה")]
    EmptyReference,
    #[error("פקודת יומן חייבת להכיל לפחות שתי שורות")]
    TooFewLines,
    #[error("סכום בשורת פקודה חייב להיות גדול מאפס")]
    NonPositiveAmount,
    #[error("סכום הפקודה גדול מדי")]
    Overflow,
    #[error("סכום גדול מהמותר")]
    TooLarge,
    #[error(
        "הפקודה אינה מאוזנת: חובה {}, זכות {}",
        format_agorot(*debit),
        format_agorot(*credit)
    )]
    Unbalanced { debit: i64, credit: i64 },
    #[error("תאריך לא תקין: {0} (בתבנית YYYY-MM-DD)")]
    InvalidDate(String),
    #[error("תחילת התקופה {from} מאוחרת מסופה {to}")]
    InvalidPeriod { from: NaiveDate, to: NaiveDate },
    #[error("מצב פקודה לא מוכר: {0} (אפשרי: טיוטה, פתוח)")]
    UnknownStatus(String),
}

pub fn parse_date(input: &str) -> Result<NaiveDate, JournalError> {
    NaiveDate::parse_from_str(input.trim(), "%Y-%m-%d")
        .map_err(|_| JournalError::InvalidDate(input.to_owned()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    Draft,
    Open,
}

impl EntryStatus {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "open",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "טיוטה",
            Self::Open => "פתוח",
        }
    }
}

impl FromStr for EntryStatus {
    type Err = JournalError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "draft" | "טיוטה" => Ok(Self::Draft),
            "open" | "פתוח" => Ok(Self::Open),
            _ => Err(JournalError::UnknownStatus(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct JournalLine {
    pub account: u32,
    pub side: Side,
    /// In agorot, always positive. The direction is given by `side`.
    pub amount: i64,
    /// Project code, absent for a line that belongs to no project.
    pub project: Option<u32>,
    /// תאריך ערך. Filled by imports, as are the two fields below.
    pub value_date: Option<NaiveDate>,
    /// אסמכתא 2
    pub second_reference: Option<String>,
    /// קוד מיון, as the imported file gave it.
    pub sort_code: Option<u32>,
}

/// One entry. `reference` and `number` together identify it within a book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub date: NaiveDate,
    /// אסמכתא
    pub reference: String,
    pub number: u32,
    pub description: String,
    pub status: EntryStatus,
    pub lines: Vec<JournalLine>,
}

impl JournalEntry {
    pub fn validate(&self) -> Result<(), JournalError> {
        if self.reference.trim().is_empty() {
            return Err(JournalError::EmptyReference);
        }
        if self.lines.len() < 2 {
            return Err(JournalError::TooFewLines);
        }
        if self.lines.iter().any(|line| line.amount <= 0) {
            return Err(JournalError::NonPositiveAmount);
        }
        if self.lines.iter().any(|line| line.amount > MAX_AMOUNT) {
            return Err(JournalError::TooLarge);
        }
        let mut totals = Totals::default();
        for line in &self.lines {
            totals.add(line)?;
        }
        if totals.debit != totals.credit {
            return Err(JournalError::Unbalanced {
                debit: totals.debit,
                credit: totals.credit,
            });
        }
        Ok(())
    }
}

/// Debit and credit sums, in agorot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub debit: i64,
    pub credit: i64,
}

impl Totals {
    fn add(&mut self, line: &JournalLine) -> Result<(), JournalError> {
        let sum = match line.side {
            Side::Debit => &mut self.debit,
            Side::Credit => &mut self.credit,
        };
        *sum = sum.checked_add(line.amount).ok_or(JournalError::Overflow)?;
        Ok(())
    }
}

/// Sums per account code over the open entries. Drafts are not part of the books yet.
pub fn account_totals(entries: &[JournalEntry]) -> Result<BTreeMap<u32, Totals>, JournalError> {
    let mut accounts = BTreeMap::<u32, Totals>::new();
    for entry in entries.iter().filter(|e| e.status == EntryStatus::Open) {
        for line in &entry.lines {
            accounts.entry(line.account).or_default().add(line)?;
        }
    }
    Ok(accounts)
}
