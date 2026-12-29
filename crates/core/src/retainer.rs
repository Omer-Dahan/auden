//! A recurring charge (ריטיינר) that a customer is billed every month.

use chrono::{Months, NaiveDate};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RetainerError {
    #[error("תיאור החיוב הוא שדה חובה")]
    EmptyDescription,
    #[error("סכום החיוב חייב להיות גדול מאפס")]
    NonPositiveAmount,
    #[error("יום החיוב בחודש חייב להיות בין 1 ל-31: {0}")]
    Day(u32),
    #[error("תאריך הסיום מוקדם מתאריך ההתחלה")]
    EndsBeforeStart,
    #[error("חודש לא תקין: {month}/{year}")]
    Month { year: i32, month: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retainer {
    /// Customer card number.
    pub customer: i64,
    /// In agorot, before VAT.
    pub amount: i64,
    /// Whether VAT is added to the amount.
    pub vat_applies: bool,
    pub description: String,
    /// Item card number.
    pub item: Option<u32>,
    /// Day of the month. Shorter months are charged on their last day.
    pub day: u32,
    pub from: NaiveDate,
    /// The last date it is active. Open ended when absent.
    pub to: Option<NaiveDate>,
}

impl Retainer {
    pub fn validate(&self) -> Result<(), RetainerError> {
        if self.description.trim().is_empty() {
            return Err(RetainerError::EmptyDescription);
        }
        if self.amount <= 0 {
            return Err(RetainerError::NonPositiveAmount);
        }
        if !(1..=31).contains(&self.day) {
            return Err(RetainerError::Day(self.day));
        }
        if self.to.is_some_and(|to| to < self.from) {
            return Err(RetainerError::EndsBeforeStart);
        }
        Ok(())
    }

    /// The date of the charge in a month, or `None` when the retainer is not active on it.
    pub fn charge_date(&self, year: i32, month: u32) -> Result<Option<NaiveDate>, RetainerError> {
        let invalid = RetainerError::Month { year, month };
        let first = NaiveDate::from_ymd_opt(year, month, 1).ok_or(invalid)?;
        let last = first
            .checked_add_months(Months::new(1))
            .and_then(|next| next.pred_opt())
            .ok_or(RetainerError::Month { year, month })?;
        let date = NaiveDate::from_ymd_opt(year, month, self.day).unwrap_or(last);
        let active = date >= self.from && self.to.is_none_or(|to| date <= to);
        Ok(active.then_some(date))
    }
}
