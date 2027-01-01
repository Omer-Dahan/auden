//! Bank deposits (הפקדות): receipt lines of cash or cheques taken to the bank. Amounts are in
//! agorot.

use std::str::FromStr;

use crate::account::Side;
use crate::journal::JournalLine;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DepositError {
    #[error("סוג הפקדה לא מוכר: {0} (אפשרי: מזומן, צ'ק)")]
    UnknownKind(String),
    #[error("בחשבון בנק חובה לציין בנק, סניף ומספר חשבון גדולים מאפס")]
    BankDetails,
    #[error("חשבון הבנק כבר קיים")]
    DuplicateBankAccount,
    #[error("כרטיס {0} כבר משויך לחשבון בנק אחר")]
    LedgerInUse(u32),
    #[error("חשבון הבנק לא נמצא ברשימת חשבונות הבנק")]
    UnknownBankAccount,
    #[error("חשבון הבנק אינו פעיל, ולכן לא מפקידים אליו")]
    InactiveBankAccount,
    #[error("קבלה {0} בוטלה, ולכן לא ניתן להפקיד ממנה")]
    CancelledReceipt(u32),
    #[error("הצ'ק בשורה {line} בקבלה {receipt} סומן כחוזר, ולכן לא ניתן להפקיד אותו")]
    BouncedCheque { receipt: u32, line: u32 },
    #[error("הצ'ק בשורה {line} בקבלה {receipt} סומן כמבוטל, ולכן לא ניתן להפקיד אותו")]
    CancelledCheque { receipt: u32, line: u32 },
    #[error("הפקדה חייבת להכיל לפחות שורה אחת")]
    NoLines,
    #[error("סכום ההפקדה גדול מדי")]
    Overflow,
    #[error("שורה {line} בקבלה {receipt} לא קיימת")]
    UnknownLine { receipt: u32, line: u32 },
    #[error("שורה {line} בקבלה {receipt} אינה מסוג ההפקדה")]
    WrongKind { receipt: u32, line: u32 },
    #[error("שורה {line} בקבלה {receipt} כבר הופקדה")]
    AlreadyDeposited { receipt: u32, line: u32 },
    #[error("תאריך ההפקדה מוקדם מתאריך קבלה {0}")]
    BeforeReceipt(u32),
}

/// The deposit type. Each has its own running number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepositKind {
    Cash,
    Cheque,
}

impl DepositKind {
    /// Stable code, the same as the payment method code of the lines it takes.
    pub fn code(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Cheque => "cheque",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cash => "מזומן",
            Self::Cheque => "צ'קים",
        }
    }
}

impl FromStr for DepositKind {
    type Err = DepositError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "cash" | "מזומן" => Ok(Self::Cash),
            "cheque" | "צ'ק" | "צ'קים" => Ok(Self::Cheque),
            _ => Err(DepositError::UnknownKind(value.to_owned())),
        }
    }
}

/// The sum of the line amounts.
pub fn total(amounts: impl IntoIterator<Item = i64>) -> Result<i64, DepositError> {
    let mut amounts = amounts.into_iter().peekable();
    if amounts.peek().is_none() {
        return Err(DepositError::NoLines);
    }
    amounts
        .try_fold(0_i64, i64::checked_add)
        .ok_or(DepositError::Overflow)
}

/// The journal lines of a deposit: the bank is debited and the cash or cheque account, where
/// the money was held, is credited.
pub fn posting(bank: u32, source: u32, total: i64) -> Vec<JournalLine> {
    let line = |account, side| JournalLine {
        project: None,
        account,
        side,
        amount: total,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    vec![line(bank, Side::Debit), line(source, Side::Credit)]
}
