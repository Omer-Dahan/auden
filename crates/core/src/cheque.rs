//! Cheques received in receipts and cheques the business issued, and the report of them by due
//! month. Amounts are in agorot.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

use crate::money::format_agorot;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChequeError {
    #[error("לא נמצא צ'ק מספר {0}")]
    NotFound(u64),
    #[error("יש כמה צ'קים במספר {0}, יש לציין בנק, סניף או כיוון (התקבל או הונפק)")]
    Ambiguous(u64),
    #[error("הצ'ק שנבחר לא נמצא")]
    UnknownCheque,
    #[error("תאריך הפרעון כבר {0}")]
    SameDueDate(NaiveDate),
    #[error("חובה לציין את שם המשתמש")]
    EmptyUser,
    #[error("שם המוטב הוא שדה חובה")]
    EmptyPayee,
    #[error("בצ'ק חובה לציין בנק, סניף, מספר וסכום גדולים מאפס")]
    Details,
    #[error("סכום התשלום חייב להיות גדול מאפס")]
    NonPositivePayment,
    #[error("אחרי ניכוי המס במקור לא נשאר סכום לכתוב בצ'ק")]
    NothingToPay,
    #[error("אין לספק חשבוניות פתוחות עד תאריך התשלום")]
    NothingOpen,
    #[error(
        "סכום התשלום {} גדול מיתרת החשבוניות הפתוחות {}",
        format_agorot(*amount),
        format_agorot(*open)
    )]
    OverPayment { amount: i64, open: i64 },
    #[error("צ'ק מספר {0} כבר נרשם באותו בנק וסניף")]
    DuplicateIssued(u64),
    #[error("סיכום הצ'קים גדול מדי")]
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChequeDirection {
    Received,
    Issued,
}

impl ChequeDirection {
    pub fn code(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Issued => "issued",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Received => "צ'קים שהתקבלו",
            Self::Issued => "צ'קים שהונפקו",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChequeStatus {
    #[default]
    Active,
    Bounced,
    Cancelled,
}

impl ChequeStatus {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Bounced => "bounced",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "תקין",
            Self::Bounced => "חזר",
            Self::Cancelled => "בוטל",
        }
    }
}

/// Where a cheque stands, derived from its stored status, its deposit and the bank matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChequeState {
    /// Received and not deposited, or issued and not yet seen at the bank.
    Open,
    /// Received and in a deposit that was not cancelled.
    Deposited,
    /// The entry of its deposit or of its supplier payment is matched to a bank line.
    Paid,
    Bounced,
    Cancelled,
}

impl ChequeState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "פתוח",
            Self::Deposited => "הופקד",
            Self::Paid => "נפרע",
            Self::Bounced => "חזר",
            Self::Cancelled => "בוטל",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChequeRecord {
    pub direction: ChequeDirection,
    pub bank: u32,
    pub branch: u32,
    pub number: u64,
    pub due: NaiveDate,
    pub amount: i64,
    /// The customer a cheque came from, or the payee of an issued one.
    pub party: String,
    pub status: ChequeStatus,
}

/// The cheques of one direction that fall due in one month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChequeMonth {
    pub direction: ChequeDirection,
    pub year: i32,
    pub month: u32,
    /// All the cheques of the month, bounced and cancelled ones included.
    pub cheques: Vec<ChequeRecord>,
    /// Active cheques only.
    pub total: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChequeReport {
    /// Received before issued, each in month order.
    pub months: Vec<ChequeMonth>,
    pub received_total: i64,
    pub issued_total: i64,
}

/// Groups the cheques due between `from` and `to`, both included.
pub fn cheque_report(
    mut cheques: Vec<ChequeRecord>,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<ChequeReport, ChequeError> {
    cheques.retain(|cheque| (from..=to).contains(&cheque.due));
    cheques.sort_by_key(|c| (c.due, c.bank, c.branch, c.number));
    let mut groups = BTreeMap::<(ChequeDirection, i32, u32), Vec<ChequeRecord>>::new();
    for cheque in cheques {
        let key = (cheque.direction, cheque.due.year(), cheque.due.month());
        groups.entry(key).or_default().push(cheque);
    }
    let mut report = ChequeReport::default();
    for ((direction, year, month), cheques) in groups {
        let total = cheques
            .iter()
            .filter(|cheque| cheque.status == ChequeStatus::Active)
            .try_fold(0_i64, |sum, cheque| sum.checked_add(cheque.amount))
            .ok_or(ChequeError::Overflow)?;
        let grand = match direction {
            ChequeDirection::Received => &mut report.received_total,
            ChequeDirection::Issued => &mut report.issued_total,
        };
        *grand = grand.checked_add(total).ok_or(ChequeError::Overflow)?;
        report.months.push(ChequeMonth {
            direction,
            year,
            month,
            cheques,
            total,
        });
    }
    Ok(report)
}
