//! The cash book (ספר קופה): the payment lines of receipts and deposits, how they are ordered,
//! filtered and identified. Amounts are in agorot.

use std::fmt;
use std::str::FromStr;

use chrono::NaiveDate;

use crate::receipt::PaymentMethod;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RegisterError {
    #[error("מזהה שורה לא תקין: {0} (לדוגמה R12-1 לקבלה, D12-1 להפקדה)")]
    BadLineId(String),
    #[error("שורת הקופה {0} לא נמצאה")]
    UnknownLine(LineId),
    #[error("אין מה לשנות")]
    NothingToChange,
    #[error("חובה לציין את שם המשתמש")]
    EmptyUser,
    #[error("השורה כבר הופקדה, אי אפשר לשנות את הסכום או את אמצעי התשלום")]
    Deposited,
    #[error("אי אפשר להפוך תקבול לצ'ק או מצ'ק לאמצעי אחר")]
    ChequeMethod,
    #[error("בשורת הפקדה אפשר לשנות תאריך, אסמכתא, הערות וחשבון בנק בלבד")]
    NotForDeposit,
    #[error("חשבון בנק אפשר לשנות רק בשורת הפקדה")]
    NotForReceipt,
    #[error("תאריך הקבלה לא יכול להיות מאוחר מתאריך ההפקדה שלה")]
    AfterDeposit,
    #[error("סכום הקבלה לא יכול להיות קטן ממה שכבר שימש לסגירת מסמכים")]
    BelowAllocated,
    #[error("יש לציין לפחות תנאי איתור אחד")]
    NoSearchTerm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineSource {
    Receipt,
    Deposit,
}

impl LineSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Receipt => "קבלה",
            Self::Deposit => "הפקדה",
        }
    }
}

/// A line of the book, named after the receipt line it is about: `R12-1` is line 1 of receipt
/// 12 and `D12-1` is the deposit of that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineId {
    pub source: LineSource,
    pub receipt: u32,
    pub line: u32,
}

impl fmt::Display for LineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.source {
            LineSource::Receipt => 'R',
            LineSource::Deposit => 'D',
        };
        write!(f, "{prefix}{}-{}", self.receipt, self.line)
    }
}

impl FromStr for LineId {
    type Err = RegisterError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid = || RegisterError::BadLineId(value.to_owned());
        let text = value.trim();
        let (source, rest) = if let Some(rest) = text.strip_prefix(['R', 'r']) {
            (LineSource::Receipt, rest)
        } else if let Some(rest) = text.strip_prefix(['D', 'd']) {
            (LineSource::Deposit, rest)
        } else {
            return Err(invalid());
        };
        let (receipt, line) = rest.split_once('-').ok_or_else(invalid)?;
        Ok(Self {
            source,
            receipt: receipt.parse().map_err(|_| invalid())?,
            line: line.parse().map_err(|_| invalid())?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterLine {
    pub id: LineId,
    /// The date of the receipt or of the deposit.
    pub date: NaiveDate,
    /// The number of the receipt or of the deposit.
    pub number: u32,
    pub method: PaymentMethod,
    pub amount: i64,
    /// Customer card number and name of the receipt.
    pub customer: i64,
    pub customer_name: String,
    /// The bank of the business that a deposit went into.
    pub deposit_bank: Option<u32>,
    /// אסמכתא
    pub reference: String,
    pub notes: String,
}

impl RegisterLine {
    pub fn cheque_number(&self) -> Option<u64> {
        match self.method {
            PaymentMethod::Cheque(cheque) => Some(cheque.number),
            _ => None,
        }
    }

    fn has_bank(&self, bank: u32) -> bool {
        self.deposit_bank == Some(bank)
            || matches!(self.method, PaymentMethod::Cheque(cheque) if cheque.bank == bank)
    }
}

/// Date order. Within a day receipts come before deposits, then by number and line.
pub fn sort(lines: &mut [RegisterLine]) {
    lines.sort_by_key(|l| (l.date, l.id.source, l.number, l.id.receipt, l.id.line));
}

/// Every condition that is set must hold. Ranges include both ends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterFilter {
    /// A payment method code, as in [`PaymentMethod::code`].
    pub method: Option<String>,
    /// The bank of a cheque or of a deposit.
    pub bank: Option<u32>,
    pub customer: Option<i64>,
    /// Part of the customer's name.
    pub customer_name: Option<String>,
    pub cheque: Option<u64>,
    pub min_amount: Option<i64>,
    pub max_amount: Option<i64>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

impl RegisterFilter {
    pub fn matches(&self, line: &RegisterLine) -> bool {
        self.method
            .as_deref()
            .is_none_or(|m| line.method.code() == m)
            && self.bank.is_none_or(|bank| line.has_bank(bank))
            && self.customer.is_none_or(|c| line.customer == c)
            && self
                .customer_name
                .as_deref()
                .is_none_or(|name| line.customer_name.contains(name.trim()))
            && self.cheque.is_none_or(|n| line.cheque_number() == Some(n))
            && self.min_amount.is_none_or(|min| line.amount >= min)
            && self.max_amount.is_none_or(|max| line.amount <= max)
            && self.from.is_none_or(|from| line.date >= from)
            && self.to.is_none_or(|to| line.date <= to)
    }
}
