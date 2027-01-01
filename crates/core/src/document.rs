//! Sales documents: their types, lines, totals and the journal lines they post.
//!
//! Money is in agorot, quantities in thousandths and VAT rates in basis points.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::NaiveDate;

use crate::account::Side;
use crate::journal::JournalLine;
use crate::money::MAX_AMOUNT;

const FULL_RATE: u32 = 10_000;
/// 99%, in basis points.
const MAX_VAT_RATE: u32 = 9_900;
const QUANTITY_SCALE: i64 = 1_000;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    #[error(
        "חשבון ההכנסות {0} מסווג כעסקאות חייבות. לחיוב ללא מע\"מ יש להגדיר חשבון הכנסות \
         עם קוד מיון של עסקאות פטורות או בשיעור אפס"
    )]
    NoZeroVatAccount(u32),
    #[error(
        "סוג מסמך לא מוכר: {0} (אפשרי: חשבונית מס, חשבונית מס/קבלה, חשבון עסקה, תעודת משלוח, תעודת החזרה, הצעת מחיר, הזמנה, חשבונית מפנקס, תעודת יציאה מהמלאי, תעודת כניסה למלאי)"
    )]
    UnknownKind(String),
    #[error("תעודת החזרה חייבת להפנות לתעודת משלוח")]
    ReturnWithoutDelivery,
    #[error("{0} אינו נרשם ביומן, ולכן אין לו פקודה היסטורית")]
    HistoryNotPosting(&'static str),
    #[error("רק תעודת החזרה מפנה לתעודת משלוח, לא {0}")]
    NotAReturn(&'static str),
    #[error("תאריך המסמך לא יכול להיות מוקדם מתאריך מסמך המקור")]
    BeforeSource,
    #[error("כמות ההחזרה של {0} גדולה מהכמות שנותרה בתעודת המשלוח")]
    ExceedsDelivered(String),
    #[error("אי אפשר להמיר {0} ל{1} (אפשר: הצעת מחיר או הזמנה לחשבונית מס או חשבונית מס/קבלה)")]
    NotConvertible(&'static str, &'static str),
    #[error("המסמך כבר הומר: {0} מספר {1}")]
    AlreadyConverted(&'static str, u32),
    #[error("המסמך כבר נרשם ביומן, המרה תרשום אותו פעמיים")]
    SourcePosted,
    #[error("תעודת החזרה אינה יכולה להירשם ביומן")]
    ReturnCannotPost,
    #[error("{0} אינה מסמך כספי ואינה יכולה להירשם ביומן")]
    StockNoteCannotPost(&'static str),
    #[error("מספר חשבונית מפנקס חייב להיות גדול מאפס")]
    PadNumberZero,
    #[error("חשבונית מפנקס מספר {0} כבר נקלטה")]
    PadNumberTaken(u32),
    #[error("אי אפשר להעתיק {0}")]
    NotCopyable(&'static str),
    #[error("שם סוג המסמך הוא שדה חובה")]
    EmptyTypeName,
    #[error("יש לבחור לקוח")]
    NoCustomer,
    #[error("מסמך חייב להכיל לפחות שורה אחת")]
    NoLines,
    #[error("תיאור השורה הוא שדה חובה")]
    EmptyDescription,
    #[error("כמות לא תקינה: {0} (מספר חיובי, עד שלוש ספרות אחרי הנקודה)")]
    Quantity(String),
    #[error("תאריך הפירעון לא יכול להיות מוקדם מתאריך המסמך")]
    DueBeforeDate,
    #[error("מחיר יחידה לא יכול להיות שלילי")]
    NegativePrice,
    #[error("שיעור המע\"מ חייב להיות בין 0 ל-99 אחוז")]
    VatRateOutOfRange,
    #[error("סכום המסמך גדול מדי")]
    Overflow,
    #[error("סכום גדול מהמותר")]
    TooLarge,
    #[error("סכום מסמך חשבונאי חייב להיות גדול מאפס")]
    ZeroTotal,
    #[error("מסמך שהופק אינו ניתן לשינוי או למחיקה")]
    Issued,
    #[error("כרטיס {0} אינו כרטיס לקוח")]
    NotACustomer(i64),
    #[error("לא הוגדר בספר {0}")]
    MissingSetting(&'static str),
    #[error("לא נמצא חשבון הכנסה עם קוד מיון {0}")]
    NoIncomeAccount(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    TaxInvoice,
    InvoiceReceipt,
    Proforma,
    DeliveryNote,
    Return,
    Quote,
    Order,
    /// An invoice written by hand in a pad, recorded under the pad's number.
    PadInvoice,
    StockOut,
    StockIn,
}

impl DocumentKind {
    pub const ALL: [Self; 10] = [
        Self::TaxInvoice,
        Self::InvoiceReceipt,
        Self::DeliveryNote,
        Self::Return,
        Self::Quote,
        Self::Order,
        Self::Proforma,
        Self::PadInvoice,
        Self::StockOut,
        Self::StockIn,
    ];

    /// Records goods moving out of or into stock, and asks for no money.
    pub fn is_stock_note(self) -> bool {
        matches!(self, Self::StockOut | Self::StockIn)
    }

    /// Quotes and orders turn into invoices.
    pub fn converts_to(self, target: Self) -> bool {
        matches!(self, Self::Quote | Self::Order)
            && matches!(target, Self::TaxInvoice | Self::InvoiceReceipt)
    }

    /// Stable code used on the command line and in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::TaxInvoice => "invoice",
            Self::InvoiceReceipt => "invoice-receipt",
            Self::Proforma => "proforma",
            Self::DeliveryNote => "delivery",
            Self::Return => "return",
            Self::Quote => "quote",
            Self::Order => "order",
            Self::PadInvoice => "pad-invoice",
            Self::StockOut => "stock-out",
            Self::StockIn => "stock-in",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TaxInvoice => "חשבונית מס",
            Self::InvoiceReceipt => "חשבונית מס/קבלה",
            Self::Proforma => "חשבון עסקה",
            Self::DeliveryNote => "תעודת משלוח",
            Self::Return => "תעודת החזרה",
            Self::Quote => "הצעת מחיר",
            Self::Order => "הזמנה",
            Self::PadInvoice => "חשבונית מפנקס",
            Self::StockOut => "תעודת יציאה מהמלאי",
            Self::StockIn => "תעודת כניסה למלאי",
        }
    }

    /// The default of a new book: only invoices are accounting documents. Each book may
    /// change it in its document type settings.
    pub fn posts_to_journal(self) -> bool {
        matches!(
            self,
            Self::TaxInvoice | Self::InvoiceReceipt | Self::PadInvoice
        )
    }
}

impl FromStr for DocumentKind {
    type Err = DocumentError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        // The name proformas had before.
        if value == "חשבונית עסקה" {
            return Ok(Self::Proforma);
        }
        Self::ALL
            .into_iter()
            .find(|kind| value == kind.code() || value == kind.label())
            .ok_or_else(|| DocumentError::UnknownKind(value.to_owned()))
    }
}

/// Parses a positive quantity such as `2` or `1.375` into thousandths.
pub fn parse_quantity(input: &str) -> Result<i64, DocumentError> {
    let invalid = || DocumentError::Quantity(input.to_owned());
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = match input.trim().split_once('.') {
        Some((_, "")) => return Err(invalid()),
        Some(parts) => parts,
        None => (input.trim(), ""),
    };
    if whole.is_empty() || !digits(whole) || !digits(fraction) || fraction.len() > 3 {
        return Err(invalid());
    }
    let whole: i64 = whole.parse().map_err(|_| invalid())?;
    let fraction: i64 = format!("{fraction:0<3}").parse().map_err(|_| invalid())?;
    whole
        .checked_mul(QUANTITY_SCALE)
        .and_then(|value| value.checked_add(fraction))
        .filter(|&value| value > 0)
        .ok_or_else(invalid)
}

/// A quantity in thousandths without trailing zeros, for example `1.5`.
pub fn format_quantity(quantity: i64) -> String {
    let text = format!(
        "{}.{:03}",
        quantity / QUANTITY_SCALE,
        quantity % QUANTITY_SCALE
    );
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `value / divisor` rounded half up, for a non-negative value.
fn round_div(value: i128, divisor: i64) -> Result<i64, DocumentError> {
    let divisor = i128::from(divisor);
    i64::try_from((value + divisor / 2) / divisor).map_err(|_| DocumentError::Overflow)
}

fn within_ceiling(amount: i64) -> Result<i64, DocumentError> {
    if amount > MAX_AMOUNT {
        return Err(DocumentError::TooLarge);
    }
    Ok(amount)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLine {
    /// Item card number. Absent for a free text line.
    pub item: Option<u32>,
    pub description: String,
    /// In thousandths.
    pub quantity: i64,
    /// In agorot, before VAT.
    pub unit_price: i64,
    /// קוד מיון of the income account. The book's default income account when absent.
    pub sort_code: Option<u32>,
    /// Project code, absent for a line that belongs to no project.
    pub project: Option<u32>,
}

impl DocumentLine {
    /// Quantity times unit price, rounded half up to a whole agora.
    pub fn total(&self) -> Result<i64, DocumentError> {
        if self.quantity <= 0 {
            return Err(DocumentError::Quantity(self.quantity.to_string()));
        }
        if self.unit_price < 0 {
            return Err(DocumentError::NegativePrice);
        }
        if self.unit_price > MAX_AMOUNT {
            return Err(DocumentError::TooLarge);
        }
        let total = round_div(
            i128::from(self.quantity) * i128::from(self.unit_price),
            QUANTITY_SCALE,
        )?;
        within_ceiling(total)
    }
}

/// The cost of a line: quantity times unit cost, rounded half up to a whole agora.
pub fn line_cost(quantity: i64, unit_cost: i64) -> Result<i64, DocumentError> {
    round_div(i128::from(quantity) * i128::from(unit_cost), QUANTITY_SCALE)
}

/// What the user writes. The number and the totals are given by the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentContent {
    pub kind: DocumentKind,
    pub date: NaiveDate,
    /// Explicit due date. When absent the customer's payment terms apply.
    pub due: Option<NaiveDate>,
    /// Customer card number.
    pub customer: i64,
    pub notes: String,
    pub lines: Vec<DocumentLine>,
}

impl DocumentContent {
    pub fn check_rate(vat_rate: u32) -> Result<(), DocumentError> {
        if vat_rate > MAX_VAT_RATE {
            return Err(DocumentError::VatRateOutOfRange);
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.lines.is_empty() {
            return Err(DocumentError::NoLines);
        }
        if self.due.is_some_and(|due| due < self.date) {
            return Err(DocumentError::DueBeforeDate);
        }
        for line in &self.lines {
            if line.description.trim().is_empty() {
                return Err(DocumentError::EmptyDescription);
            }
            line.total()?;
        }
        Ok(())
    }

    /// VAT is computed once on the subtotal, not line by line, and rounded half up.
    pub fn totals(&self, vat_rate: u32) -> Result<DocumentTotals, DocumentError> {
        Self::check_rate(vat_rate)?;
        let mut subtotal = 0_i64;
        for line in &self.lines {
            subtotal = subtotal
                .checked_add(line.total()?)
                .ok_or(DocumentError::Overflow)?;
        }
        let vat = round_div(
            i128::from(subtotal) * i128::from(vat_rate),
            FULL_RATE.into(),
        )?;
        Ok(DocumentTotals {
            subtotal,
            vat,
            total: within_ceiling(subtotal.checked_add(vat).ok_or(DocumentError::Overflow)?)?,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentTotals {
    pub subtotal: i64,
    pub vat: i64,
    pub total: i64,
}

impl DocumentTotals {
    /// Takes the VAT out of an amount that already includes it, so that the total stays exactly
    /// the money that was paid.
    pub fn from_gross(total: i64, vat_rate: u32) -> Result<Self, DocumentError> {
        DocumentContent::check_rate(vat_rate)?;
        let vat = round_div(
            i128::from(total) * i128::from(vat_rate),
            i64::from(FULL_RATE + vat_rate),
        )?;
        Ok(Self {
            subtotal: total - vat,
            vat,
            total,
        })
    }
}

/// Checks that returned goods were delivered and not returned already. `returned` holds the
/// lines of the earlier returns. A line matches by description, unit price and sort code.
pub fn check_return(
    delivered: &[DocumentLine],
    returned: &[DocumentLine],
    wanted: &[DocumentLine],
) -> Result<(), DocumentError> {
    let mut left = BTreeMap::<(&str, i64, Option<u32>), i128>::new();
    let signed = delivered
        .iter()
        .map(|line| (line, 1))
        .chain(returned.iter().chain(wanted).map(|line| (line, -1)));
    for (line, sign) in signed {
        *left
            .entry((line.description.trim(), line.unit_price, line.sort_code))
            .or_default() += sign * i128::from(line.quantity);
    }
    match left.into_iter().find(|&(_, quantity)| quantity < 0) {
        Some(((description, ..), _)) => {
            Err(DocumentError::ExceedsDelivered(description.to_owned()))
        }
        None => Ok(()),
    }
}

/// Income account and project that a net amount is booked to.
pub type IncomeKey = (u32, Option<u32>);

/// The journal lines of an accounting document: the receivable is debited with the total, each
/// income account is credited with its share and the VAT account with the VAT.
/// `income` holds an account and a line total for every document line.
pub fn posting(
    totals: DocumentTotals,
    receivable: u32,
    vat_account: Option<u32>,
    income: &[(IncomeKey, i64)],
) -> Result<Vec<JournalLine>, DocumentError> {
    if totals.total <= 0 {
        return Err(DocumentError::ZeroTotal);
    }
    let mut credits = BTreeMap::<IncomeKey, i64>::new();
    for &(key, amount) in income {
        // The sum of all line totals is the subtotal, which was checked for overflow.
        *credits.entry(key).or_default() += amount;
    }
    let mut lines = vec![JournalLine {
        project: None,
        account: receivable,
        side: Side::Debit,
        amount: totals.total,
        value_date: None,
        second_reference: None,
        sort_code: None,
    }];
    let credit = |((account, project), amount)| JournalLine {
        account,
        project,
        side: Side::Credit,
        amount,
        value_date: None,
        second_reference: None,
        sort_code: None,
    };
    lines.extend(credits.into_iter().filter(|&(_, a)| a > 0).map(credit));
    if totals.vat > 0 {
        let account = vat_account.ok_or(DocumentError::MissingSetting("חשבון מע\"מ עסקאות"))?;
        lines.push(credit(((account, None), totals.vat)));
    }
    Ok(lines)
}
