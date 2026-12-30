//! Allocation numbers of the tax authority (Israel Invoices): which invoices need one and whether
//! an original may be printed. Amounts are in agorot.

use std::str::FromStr;

use chrono::NaiveDate;

use crate::customer::Customer;
use crate::document::DocumentKind;

/// How many of the rightmost digits are printed and reported.
const SHORT_DIGITS: usize = 9;
/// The longest number the authority hands out.
const MAX_DIGITS: usize = 30;

const NOTE_NO_DEDUCTION: &str = "אין לנכות מס תשומות בגין חשבונית זו";
const NOTE_REVERSE_CHARGE: &str = "בגין חשבונית זו לקוח חייב לדווח חשבונית עצמית";
/// `action` of an invoice issued under reverse charge.
const ACTION_REVERSE_CHARGE: u8 = 3;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaxAllocationError {
    #[error("מספר הקצאה חייב להכיל 9 עד 30 ספרות: {0}")]
    Number(String),
    #[error("סטטוס הקצאה לא מוכר: {0}")]
    UnknownStatus(String),
    #[error("החלטה לא מוכרת: {0}")]
    UnknownDecision(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationStatus {
    NotRequired,
    /// The customer card does not say whether a number is needed.
    NeedsDetails,
    Pending,
    /// A request went out and no answer came back.
    Unknown,
    Error,
    Approved,
    Refused,
    DecisionPending,
    DecisionSent,
}

impl AllocationStatus {
    pub const ALL: [Self; 9] = [
        Self::NotRequired,
        Self::NeedsDetails,
        Self::Pending,
        Self::Unknown,
        Self::Error,
        Self::Approved,
        Self::Refused,
        Self::DecisionPending,
        Self::DecisionSent,
    ];

    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotRequired => "not_required",
            Self::NeedsDetails => "needs_details",
            Self::Pending => "pending",
            Self::Unknown => "unknown",
            Self::Error => "error",
            Self::Approved => "approved",
            Self::Refused => "refused",
            Self::DecisionPending => "decision_pending",
            Self::DecisionSent => "decision_sent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NotRequired => "לא נדרש מספר הקצאה",
            Self::NeedsDetails => "חסר ח.פ. או סימון עוסק מורשה",
            Self::Pending => "ממתין למספר הקצאה",
            Self::Unknown => "לא התקבלה תשובה, ייתכן שהמספר הוקצה",
            Self::Error => "הבקשה למספר הקצאה נכשלה",
            Self::Approved => "התקבל מספר הקצאה",
            Self::Refused => "הרשות לא אישרה מספר",
            Self::DecisionPending => "ההחלטה עוד לא נקלטה ברשות",
            Self::DecisionSent => "ההחלטה נקלטה ברשות",
        }
    }
}

impl FromStr for AllocationStatus {
    type Err = TaxAllocationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|status| value == status.code())
            .ok_or_else(|| TaxAllocationError::UnknownStatus(value.to_owned()))
    }
}

/// What the dealer chose after a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Cancel,
    Continue,
    Reverse,
    Hearing,
}

impl Decision {
    pub const ALL: [Self; 4] = [Self::Cancel, Self::Continue, Self::Reverse, Self::Hearing];

    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Continue => "continue",
            Self::Reverse => "reverse",
            Self::Hearing => "hearing",
        }
    }
}

impl FromStr for Decision {
    type Err = TaxAllocationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|decision| value == decision.code())
            .ok_or_else(|| TaxAllocationError::UnknownDecision(value.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationNumber(String);

impl ConfirmationNumber {
    pub fn parse(input: &str) -> Result<Self, TaxAllocationError> {
        let digits = input.trim();
        if !(SHORT_DIGITS..=MAX_DIGITS).contains(&digits.len())
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(TaxAllocationError::Number(input.to_owned()));
        }
        Ok(Self(digits.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The 9 rightmost digits.
    pub fn short(&self) -> &str {
        &self.0[self.0.len() - SHORT_DIGITS..]
    }
}

/// The amount before VAT above which invoices dated `from` or later need a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threshold {
    pub from: NaiveDate,
    pub amount: i64,
}

/// The threshold in force on `date`, or `None` before the first one. Any order is accepted.
pub fn threshold_on(thresholds: &[Threshold], date: NaiveDate) -> Option<i64> {
    thresholds
        .iter()
        .filter(|threshold| threshold.from <= date)
        .max_by_key(|threshold| threshold.from)
        .map(|threshold| threshold.amount)
}

/// The facts of an issued document that decide whether it needs a number.
#[derive(Debug, Clone, Copy)]
pub struct Invoice<'a> {
    pub kind: DocumentKind,
    pub date: NaiveDate,
    /// Before VAT.
    pub subtotal: i64,
    pub vat: i64,
    pub customer: &'a Customer,
    /// Whether the customer is a VAT dealer; `None` when the card does not say.
    pub vat_dealer: Option<bool>,
    pub book_vat_exempt: bool,
}

/// `NotRequired`, `NeedsDetails` or `Pending`. A customer with no ID number is a private one,
/// and every VAT dealer is taken to ask for a number.
pub fn requirement(invoice: &Invoice<'_>, thresholds: &[Threshold]) -> AllocationStatus {
    let taxed_invoice = matches!(
        invoice.kind,
        DocumentKind::TaxInvoice | DocumentKind::InvoiceReceipt
    ) && invoice.vat > 0
        && !invoice.book_vat_exempt;
    let above = threshold_on(thresholds, invoice.date)
        .is_some_and(|threshold| invoice.subtotal > threshold);
    if !taxed_invoice || !above || invoice.customer.tax_id.is_none() {
        return AllocationStatus::NotRequired;
    }
    match invoice.vat_dealer {
        Some(true) => AllocationStatus::Pending,
        Some(false) => AllocationStatus::NotRequired,
        None => AllocationStatus::NeedsDetails,
    }
}

/// The allocation state of one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxAllocation {
    pub document: i64,
    /// The identifier sent to the authority.
    pub invoice_id: String,
    pub action: Option<u8>,
    pub status: AllocationStatus,
    pub confirmation_number: Option<ConfirmationNumber>,
    pub decision: Option<Decision>,
}

/// Whether the original of a document may be printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintGate {
    Allowed,
    /// Allowed, with a sentence that must be printed on the document.
    AllowedWithNote(String),
    /// Refused, with the reason.
    Blocked(&'static str),
}

/// `None` is a document that was never checked, such as an old or an imported one.
pub fn print_gate(allocation: Option<&TaxAllocation>) -> PrintGate {
    let Some(allocation) = allocation else {
        return PrintGate::Allowed;
    };
    let status = allocation.status;
    match status {
        AllocationStatus::NotRequired => PrintGate::Allowed,
        AllocationStatus::Approved => match &allocation.confirmation_number {
            Some(number) => {
                let number = format!("מספר הקצאה: {}", number.short());
                PrintGate::AllowedWithNote(if allocation.action == Some(ACTION_REVERSE_CHARGE) {
                    format!("{NOTE_REVERSE_CHARGE}. {number}")
                } else {
                    number
                })
            }
            None => PrintGate::Blocked(status.label()),
        },
        AllocationStatus::DecisionSent => match allocation.decision {
            Some(Decision::Continue) => PrintGate::AllowedWithNote(NOTE_NO_DEDUCTION.to_owned()),
            // The document is cancelled in the book, and prints as such.
            Some(Decision::Cancel | Decision::Reverse) => PrintGate::Allowed,
            Some(Decision::Hearing) | None => PrintGate::Blocked(status.label()),
        },
        AllocationStatus::NeedsDetails
        | AllocationStatus::Pending
        | AllocationStatus::Unknown
        | AllocationStatus::Error
        | AllocationStatus::Refused
        | AllocationStatus::DecisionPending => PrintGate::Blocked(status.label()),
    }
}
