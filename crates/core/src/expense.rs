//! A supplier expense invoice (חשבונית הוצאה) with input VAT (מע"מ תשומות).

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::account::Side;
use crate::journal::JournalLine;
use crate::money::format_agorot;

/// Name of the document type, also the journal reference of its entries.
pub const LABEL: &str = "חשבונית הוצאה";

/// How far a supplier's VAT may be from ours, in agorot, because of how each one rounds.
const ROUNDING_TOLERANCE: i64 = 100;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExpenseError {
    #[error("מספר החשבונית של הספק הוא שדה חובה")]
    EmptySupplierNumber,
    #[error("כרטיס {0} אינו ספק")]
    NotASupplier(i64),
    #[error("חשבונית הוצאה חייבת להכיל לפחות שורה אחת")]
    NoLines,
    #[error("תיאור שורה הוא שדה חובה")]
    EmptyDescription,
    #[error("סכום לפני מע\"מ חייב להיות גדול מאפס")]
    NonPositiveAmount,
    #[error("שיעור מע\"מ חייב להיות בין 0 ל-99.99 אחוזים")]
    InvalidRate,
    #[error(
        "סכום המע\"מ {} אינו תואם לשיעור המע\"מ (צפוי {})",
        format_agorot(*given),
        format_agorot(*expected)
    )]
    VatMismatch { given: i64, expected: i64 },
    #[error(
        "בחשבונית עם תשומות ותשומות ציוד יחד, המע\"מ בכל שורה חייב להתאים לקוד המיון \
         (נרשם {}, צפוי {}). יש לקלוט כשתי חשבוניות נפרדות",
        format_agorot(*given),
        format_agorot(*expected)
    )]
    VatSplit { given: i64, expected: i64 },
    #[error("תאריך הפירעון מוקדם מתאריך החשבונית")]
    DueBeforeDate,
    #[error("חשבונית הוצאה {0} כבר נסגרה בתשלום, אי אפשר לעדכן אותה")]
    Closed(u32),
    #[error("לא נמצאה חשבונית הוצאה מספר {0}")]
    NotFound(u32),
    #[error("סכום החשבונית גדול מדי")]
    Overflow,
    #[error("חשבון {0} אינו חשבון הוצאה")]
    NotAnExpenseAccount(u32),
    #[error("אין חשבון הוצאה עם קוד מיון {0}")]
    NoExpenseAccount(u32),
    #[error("מספר הרשימון במכס הוא שדה חובה")]
    EmptyCustomsNumber,
    #[error("רשימון {customs_number} כבר נקלט כרשימון יבוא מספר {existing}")]
    DuplicateCustomsNumber {
        customs_number: String,
        existing: u32,
    },
    #[error("לחשבון {0} אין קוד מיון של תשומות")]
    NotAnInputAccount(u32),
    #[error("חשבונית ספק {supplier_number} מתאריך {date} כבר נקלטה כחשבונית הוצאה מספר {existing}")]
    Duplicate {
        supplier_number: String,
        date: NaiveDate,
        existing: u32,
    },
}

/// Where a line is charged: an expense account, or the expense account of a sort code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpenseTarget {
    Account(u32),
    SortCode(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseLine {
    pub description: String,
    pub target: ExpenseTarget,
    /// Before VAT, in agorot.
    pub amount: i64,
    /// In basis points.
    pub vat_rate: u32,
    /// As printed on the supplier's invoice, in agorot.
    pub vat: i64,
}

/// The VAT on a net amount, rounded half up.
pub fn vat_on(amount: i64, rate: u32) -> Result<i64, ExpenseError> {
    let vat = (i128::from(amount) * i128::from(rate) + 5_000) / 10_000;
    i64::try_from(vat).map_err(|_| ExpenseError::Overflow)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpenseTotals {
    pub subtotal: i64,
    pub vat: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseContent {
    /// Card number of the supplier.
    pub supplier: i64,
    /// The number the supplier printed on the invoice.
    pub supplier_number: String,
    pub date: NaiveDate,
    /// Without one, the payment days of the supplier's card apply.
    pub due: Option<NaiveDate>,
    /// Path of the scanned document.
    pub scan_path: Option<String>,
    pub lines: Vec<ExpenseLine>,
}

impl ExpenseContent {
    pub fn validate(&self) -> Result<(), ExpenseError> {
        if self.supplier_number.trim().is_empty() {
            return Err(ExpenseError::EmptySupplierNumber);
        }
        if self.due.is_some_and(|due| due < self.date) {
            return Err(ExpenseError::DueBeforeDate);
        }
        if self.lines.is_empty() {
            return Err(ExpenseError::NoLines);
        }
        for line in &self.lines {
            if line.description.trim().is_empty() {
                return Err(ExpenseError::EmptyDescription);
            }
            if line.amount <= 0 {
                return Err(ExpenseError::NonPositiveAmount);
            }
            if line.vat_rate >= 10_000 {
                return Err(ExpenseError::InvalidRate);
            }
            let expected = vat_on(line.amount, line.vat_rate)?;
            let exact = line.vat_rate == 0;
            let tolerance = if exact { 0 } else { ROUNDING_TOLERANCE };
            if line.vat < 0 || line.vat.abs_diff(expected) > tolerance.unsigned_abs() {
                return Err(ExpenseError::VatMismatch {
                    given: line.vat,
                    expected,
                });
            }
        }
        Ok(())
    }

    pub fn totals(&self) -> Result<ExpenseTotals, ExpenseError> {
        let sum = |mut values: std::slice::Iter<'_, ExpenseLine>, of: fn(&ExpenseLine) -> i64| {
            values
                .try_fold(0_i64, |sum, line| sum.checked_add(of(line)))
                .ok_or(ExpenseError::Overflow)
        };
        let subtotal = sum(self.lines.iter(), |line| line.amount)?;
        let vat = sum(self.lines.iter(), |line| line.vat)?;
        let total = subtotal.checked_add(vat).ok_or(ExpenseError::Overflow)?;
        Ok(ExpenseTotals {
            subtotal,
            vat,
            total,
        })
    }
}

/// Journal lines of an invoice: the expense accounts and the input VAT are debited, the supplier
/// payable is credited. `charges` holds the account and line of every invoice line. Without an
/// input VAT account the VAT cannot be deducted and is part of the expense.
pub fn posting(
    totals: ExpenseTotals,
    charges: &[(u32, &ExpenseLine)],
    input_vat: Option<u32>,
    payable: u32,
) -> Result<Vec<JournalLine>, ExpenseError> {
    let mut expenses = BTreeMap::<u32, i64>::new();
    for &(account, line) in charges {
        let cost = match input_vat {
            Some(_) => line.amount,
            None => line
                .amount
                .checked_add(line.vat)
                .ok_or(ExpenseError::Overflow)?,
        };
        let sum = expenses.entry(account).or_default();
        *sum = sum.checked_add(cost).ok_or(ExpenseError::Overflow)?;
    }
    let debit = |(account, amount)| JournalLine {
        project: None,
        account,
        side: Side::Debit,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    let mut lines: Vec<JournalLine> = expenses.into_iter().map(debit).collect();
    if let Some(account) = input_vat.filter(|_| totals.vat > 0) {
        lines.push(debit((account, totals.vat)));
    }
    lines.push(JournalLine {
        project: None,
        account: payable,
        side: Side::Credit,
        amount: totals.total,
        value_date: None,
        second_reference: None,
        sort_code: None,
    });
    Ok(lines)
}
