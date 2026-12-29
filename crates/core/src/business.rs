//! A business (עוסק) and the validation rules for its details.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BusinessError {
    #[error("שם העסק הוא שדה חובה")]
    EmptyName,
    #[error("מספר עוסק חייב להכיל 8 או 9 ספרות")]
    DealerNumberLength,
    #[error("מספר ח.פ חייב להכיל 9 ספרות")]
    CompanyNumberLength,
    #[error("ספרת הביקורת של המספר {0} שגויה")]
    CheckDigit(String),
    #[error("סוג עוסק לא מוכר: {0} (אפשרי: מורשה, פטור, חברה)")]
    UnknownType(String),
    #[error("מצב מע\"מ לא מוכר: {0} (אפשרי: חייב, פטור)")]
    UnknownVatStatus(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusinessType {
    Licensed,
    Exempt,
    Company,
}

impl BusinessType {
    /// Stable code used on the command line and in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Licensed => "licensed",
            Self::Exempt => "exempt",
            Self::Company => "company",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Licensed => "עוסק מורשה",
            Self::Exempt => "עוסק פטור",
            Self::Company => "חברה בע\"מ",
        }
    }

    pub fn default_vat_status(self) -> VatStatus {
        match self {
            Self::Exempt => VatStatus::Exempt,
            Self::Licensed | Self::Company => VatStatus::Liable,
        }
    }
}

impl FromStr for BusinessType {
    type Err = BusinessError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "licensed" | "מורשה" | "עוסק מורשה" => Ok(Self::Licensed),
            "exempt" | "פטור" | "עוסק פטור" => Ok(Self::Exempt),
            "company" | "חברה" | "חברה בע\"מ" => Ok(Self::Company),
            _ => Err(BusinessError::UnknownType(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VatStatus {
    Liable,
    Exempt,
}

impl VatStatus {
    /// Stable code used on the command line and in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Liable => "liable",
            Self::Exempt => "exempt",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Liable => "חייב",
            Self::Exempt => "פטור",
        }
    }
}

impl FromStr for VatStatus {
    type Err = BusinessError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "liable" | "חייב" => Ok(Self::Liable),
            "exempt" | "פטור" => Ok(Self::Exempt),
            _ => Err(BusinessError::UnknownVatStatus(value.to_owned())),
        }
    }
}

/// A validated עוסק or ח.פ number, always held as 9 digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusinessNumber(String);

impl BusinessNumber {
    /// Parses the number of a business of the given type.
    pub fn parse(input: &str, kind: BusinessType) -> Result<Self, BusinessError> {
        if kind == BusinessType::Company && input.trim().len() != 9 {
            return Err(BusinessError::CompanyNumberLength);
        }
        input.parse()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Parses a number of either kind, for lookups where the business type is not known yet.
impl FromStr for BusinessNumber {
    type Err = BusinessError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let input = input.trim();
        if !matches!(input.len(), 8 | 9) || !input.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BusinessError::DealerNumberLength);
        }
        let padded = format!("{input:0>9}");
        if !has_valid_check_digit(&padded) {
            return Err(BusinessError::CheckDigit(input.to_owned()));
        }
        Ok(Self(padded))
    }
}

/// The Israeli check digit shared by ת"ז, עוסק and ח.פ numbers, over 9 ASCII digits.
/// Weights alternate 1 and 2 and the digits of each product are summed. All zeros is rejected.
pub(crate) fn has_valid_check_digit(padded: &str) -> bool {
    let sum: u32 = padded
        .bytes()
        .zip([1, 2].into_iter().cycle())
        .map(|(digit, weight)| {
            let product = u32::from(digit - b'0') * weight;
            product / 10 + product % 10
        })
        .sum();
    sum != 0 && sum % 10 == 0
}

impl fmt::Display for BusinessNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Business {
    pub name: String,
    pub number: BusinessNumber,
    pub kind: BusinessType,
    pub address: String,
    pub phone: String,
    pub email: String,
    pub start_year: Option<u16>,
    pub active: bool,
    pub vat_status: VatStatus,
}
