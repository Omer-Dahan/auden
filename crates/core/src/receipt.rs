//! Receipts (קבלות): how the money was paid and which documents it closes. Amounts are in agorot.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::account::Side;
use crate::journal::JournalLine;
use crate::money::MAX_AMOUNT;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptError {
    #[error("קבלה חייבת להכיל לפחות אמצעי תשלום אחד")]
    NoPayments,
    #[error("סכום חייב להיות גדול מאפס")]
    NotPositive,
    #[error("בצ'ק חובה לציין בנק, סניף ומספר צ'ק גדולים מאפס")]
    ChequeDetails,
    #[error("סכום הקבלה גדול מדי")]
    Overflow,
    #[error("סכום גדול מהמותר")]
    TooLarge,
    #[error("בכרטיס הלקוח ניכוי במקור של 100%, לכן לא ניתן לקבל ממנו תשלום")]
    FullWithholding,
    #[error("אפשר לסגור בקבלה רק חשבונית מס או חשבונית עסקה, לא {0}")]
    NotClosable(&'static str),
    #[error("המסמך {0} מספר {1} שייך ללקוח אחר")]
    OtherCustomer(&'static str, u32),
    #[error("סכום ההקצאה {amount} גדול מהיתרה הלא מוקצית בקבלה {available}")]
    ExceedsReceipt { amount: String, available: String },
    #[error("סכום ההקצאה {amount} גדול מהיתרה הפתוחה במסמך {balance}")]
    ExceedsBalance { amount: String, balance: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cheque {
    pub bank: u32,
    pub branch: u32,
    pub number: u64,
    /// תאריך פירעון.
    pub due: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentMethod {
    Cash,
    Cheque(Cheque),
    BankTransfer,
    CreditCard,
}

impl PaymentMethod {
    /// Stable code used on the command line and in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Cheque(_) => "cheque",
            Self::BankTransfer => "transfer",
            Self::CreditCard => "card",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cash => "מזומן",
            Self::Cheque(_) => "צ'ק",
            Self::BankTransfer => "העברה בנקאית",
            Self::CreditCard => "כרטיס אשראי",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payment {
    pub method: PaymentMethod,
    pub amount: i64,
}

/// What the user writes. The number is given by the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptContent {
    pub date: NaiveDate,
    /// Customer card number.
    pub customer: i64,
    pub notes: String,
    pub payments: Vec<Payment>,
}

impl ReceiptContent {
    /// Validates the payment lines and returns their sum.
    pub fn total(&self) -> Result<i64, ReceiptError> {
        if self.payments.is_empty() {
            return Err(ReceiptError::NoPayments);
        }
        self.payments.iter().try_fold(0_i64, |sum, payment| {
            if payment.amount <= 0 {
                return Err(ReceiptError::NotPositive);
            }
            if let PaymentMethod::Cheque(cheque) = payment.method
                && (cheque.bank == 0 || cheque.branch == 0 || cheque.number == 0)
            {
                return Err(ReceiptError::ChequeDetails);
            }
            let sum = sum
                .checked_add(payment.amount)
                .ok_or(ReceiptError::Overflow)?;
            if sum > MAX_AMOUNT {
                return Err(ReceiptError::TooLarge);
            }
            Ok(sum)
        })
    }
}

/// The journal lines of a receipt: each payment account is debited with what was paid into it
/// and the receivable is credited with the total. `payments` holds an account and an amount for
/// every payment line, of a receipt whose total was already checked.
pub fn posting(receivable: u32, payments: &[(u32, i64)]) -> Vec<JournalLine> {
    let mut debits = BTreeMap::<u32, i64>::new();
    for &(account, amount) in payments {
        *debits.entry(account).or_default() += amount;
    }
    let total = debits.values().sum();
    let mut lines: Vec<JournalLine> = debits
        .into_iter()
        .map(|(account, amount)| JournalLine {
            project: None,
            account,
            side: Side::Debit,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        })
        .collect();
    lines.push(JournalLine {
        project: None,
        account: receivable,
        side: Side::Credit,
        amount: total,
        value_date: None,
        second_reference: None,
        sort_code: None,
    });
    lines
}
