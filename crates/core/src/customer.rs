//! A customer or supplier card (כרטיס לקוח / ספק) and its validation rules.

use std::fmt;
use std::str::FromStr;

use crate::business::has_valid_check_digit;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CustomerError {
    #[error("שם הלקוח או הספק הוא שדה חובה")]
    EmptyName,
    #[error("ת\"ז או ח.פ חייבים להכיל 8 או 9 ספרות")]
    TaxIdLength,
    #[error("ספרת הביקורת של ת\"ז או ח.פ {0} שגויה")]
    TaxIdCheckDigit(String),
    #[error("סוג כרטיס לא מוכר: {0} (אפשרי: לקוח, ספק, שניהם)")]
    UnknownKind(String),
    #[error("אחוז ניכוי במקור לא תקין: {0} (מספר בין 0 ל-100, עד שתי ספרות אחרי הנקודה)")]
    WithholdingRate(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Customer,
    Supplier,
    Both,
}

impl CardKind {
    /// Stable code used on the command line and in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Customer => "customer",
            Self::Supplier => "supplier",
            Self::Both => "both",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Customer => "לקוח",
            Self::Supplier => "ספק",
            Self::Both => "שניהם",
        }
    }
}

impl FromStr for CardKind {
    type Err = CustomerError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "customer" | "לקוח" => Ok(Self::Customer),
            "supplier" | "ספק" => Ok(Self::Supplier),
            "both" | "שניהם" => Ok(Self::Both),
            _ => Err(CustomerError::UnknownKind(value.to_owned())),
        }
    }
}

/// A ת"ז or ח.פ with a correct check digit, always held as 9 digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxId(String);

impl TaxId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for TaxId {
    type Err = CustomerError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let input = input.trim();
        if !matches!(input.len(), 8 | 9) || !input.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CustomerError::TaxIdLength);
        }
        let padded = format!("{input:0>9}");
        if !has_valid_check_digit(&padded) {
            return Err(CustomerError::TaxIdCheckDigit(input.to_owned()));
        }
        Ok(Self(padded))
    }
}

/// Withholding tax rate (ניכוי מס במקור), held in hundredths of a percent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WithholdingRate(u16);

impl WithholdingRate {
    const MAX: u16 = 10_000;

    pub fn from_hundredths(value: u16) -> Result<Self, CustomerError> {
        if value > Self::MAX {
            return Err(CustomerError::WithholdingRate(Self(value).to_string()));
        }
        Ok(Self(value))
    }

    pub fn hundredths(self) -> u16 {
        self.0
    }
}

impl FromStr for WithholdingRate {
    type Err = CustomerError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let invalid = || CustomerError::WithholdingRate(input.to_owned());
        let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        let (whole, fraction) = match input.trim().split_once('.') {
            Some((_, "")) => return Err(invalid()),
            Some(parts) => parts,
            None => (input.trim(), ""),
        };
        if !digits(whole) || !digits(fraction) || fraction.len() > 2 {
            return Err(invalid());
        }
        let whole: u16 = whole.parse().map_err(|_| invalid())?;
        let fraction: u16 = format!("{fraction:0<2}").parse().map_err(|_| invalid())?;
        whole
            .checked_mul(100)
            .and_then(|value| value.checked_add(fraction))
            .and_then(|value| Self::from_hundredths(value).ok())
            .ok_or_else(invalid)
    }
}

/// The percentage without trailing zeros, for example `5.5`.
impl fmt::Display for WithholdingRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (whole, fraction) = (self.0 / 100, self.0 % 100);
        match fraction {
            0 => write!(f, "{whole}"),
            _ if fraction % 10 == 0 => write!(f, "{whole}.{}", fraction / 10),
            _ => write!(f, "{whole}.{fraction:02}"),
        }
    }
}

/// The details of a card. The card number is assigned by the book that stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Customer {
    pub name: String,
    pub kind: CardKind,
    pub tax_id: Option<TaxId>,
    pub address: String,
    pub city: String,
    pub contact: String,
    pub phone: String,
    pub email: String,
    pub payment_days: u16,
    pub withholding: WithholdingRate,
    pub active: bool,
}
