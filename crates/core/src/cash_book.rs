//! Single-entry bookkeeping (ספר תקבולים ותשלומים) of an עצמאי: rows and their summaries.
//!
//! An amount is what actually changed hands, VAT included. Money is in agorot and VAT rates are
//! in basis points, so 18% is 1800.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{Datelike, NaiveDate};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CashError {
    #[error("אסמכתא היא שדה חובה")]
    EmptyReference,
    #[error("הסכום חייב להיות גדול מאפס")]
    NonPositiveAmount,
    #[error("שיעור המע\"מ חייב להיות בין 0 ל-100 אחוז")]
    VatRateOutOfRange,
    #[error("סכום המע\"מ חייב להיות בין אפס לסכום התנועה")]
    VatOutOfRange,
    #[error("ניכוי המס במקור חייב להיות בין אפס לסכום התנועה")]
    WithholdingOutOfRange,
    #[error("הסיכום גדול מדי")]
    Overflow,
    #[error("סוג תנועה לא מוכר: {0} (אפשרי: הכנסה, הוצאה)")]
    UnknownKind(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashKind {
    Income,
    Expense,
}

impl CashKind {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Income => "income",
            Self::Expense => "expense",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Income => "הכנסה",
            Self::Expense => "הוצאה",
        }
    }
}

impl FromStr for CashKind {
    type Err = CashError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "income" | "הכנסה" => Ok(Self::Income),
            "expense" | "הוצאה" => Ok(Self::Expense),
            _ => Err(CashError::UnknownKind(value.to_owned())),
        }
    }
}

const FULL_RATE: u32 = 10_000;

/// The VAT contained in a VAT-inclusive amount, rounded half up to a whole agora.
pub fn included_vat(amount: i64, rate: u32) -> Result<i64, CashError> {
    if amount <= 0 {
        return Err(CashError::NonPositiveAmount);
    }
    if rate > FULL_RATE {
        return Err(CashError::VatRateOutOfRange);
    }
    let divisor = i128::from(FULL_RATE + rate);
    let vat = (i128::from(amount) * i128::from(rate) + divisor / 2) / divisor;
    i64::try_from(vat).map_err(|_| CashError::Overflow)
}

/// One row of the book. Its year and month are those of `date`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashRow {
    pub date: NaiveDate,
    pub description: String,
    pub kind: CashKind,
    pub amount: i64,
    pub vat_rate: u32,
    /// Kept as entered, since only part of the VAT of some expenses may be claimed.
    pub vat_amount: i64,
    /// ניכוי מס במקור
    pub withholding: i64,
    /// אסמכתא
    pub reference: String,
}

impl CashRow {
    pub fn validate(&self) -> Result<(), CashError> {
        if self.amount <= 0 {
            return Err(CashError::NonPositiveAmount);
        }
        if self.vat_rate > FULL_RATE {
            return Err(CashError::VatRateOutOfRange);
        }
        if !(0..=self.amount).contains(&self.vat_amount) {
            return Err(CashError::VatOutOfRange);
        }
        if !(0..=self.amount).contains(&self.withholding) {
            return Err(CashError::WithholdingOutOfRange);
        }
        if self.reference.trim().is_empty() {
            return Err(CashError::EmptyReference);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CashTotals {
    pub income: i64,
    pub expenses: i64,
    /// VAT collected on income.
    pub vat_collected: i64,
    /// VAT paid on expenses.
    pub vat_paid: i64,
}

impl CashTotals {
    /// Income less expenses, both without their VAT.
    pub fn net(self) -> i64 {
        (self.income - self.vat_collected) - (self.expenses - self.vat_paid)
    }

    fn add(&mut self, row: &CashRow) -> Result<(), CashError> {
        let (amount, vat) = match row.kind {
            CashKind::Income => (&mut self.income, &mut self.vat_collected),
            CashKind::Expense => (&mut self.expenses, &mut self.vat_paid),
        };
        *amount = amount.checked_add(row.amount).ok_or(CashError::Overflow)?;
        // VAT never exceeds its amount, so this sum fits whenever the one above does.
        *vat += row.vat_amount;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearSummary {
    /// Keyed by month number, only months that have rows.
    pub months: BTreeMap<u32, CashTotals>,
    pub total: CashTotals,
}

/// Summarizes the valid `rows` dated in `year`, per month and for the whole year.
pub fn year_summary(rows: &[CashRow], year: i32) -> Result<YearSummary, CashError> {
    let mut months = BTreeMap::<u32, CashTotals>::new();
    let mut total = CashTotals::default();
    for row in rows.iter().filter(|row| row.date.year() == year) {
        total.add(row)?;
        months.entry(row.date.month()).or_default().add(row)?;
    }
    Ok(YearSummary { months, total })
}
