//! An account of the chart of accounts (חשבון) and its validation rules.

use std::str::FromStr;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    #[error("קוד חשבון חייב להיות מספר חיובי")]
    ZeroCode,
    #[error("שם החשבון הוא שדה חובה")]
    EmptyName,
    #[error("צד לא מוכר: {0} (אפשרי: חובה, זכות)")]
    UnknownSide(String),
    #[error("סוג חשבון לא מוכר: {0} (אפשרי: נכס, התחייבות, הון, הכנסה, הוצאה)")]
    UnknownType(String),
}

/// Debit (חובה) or credit (זכות).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Debit,
    Credit,
}

impl Side {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Debit => "חובה",
            Self::Credit => "זכות",
        }
    }
}

impl FromStr for Side {
    type Err = AccountError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "debit" | "חובה" => Ok(Self::Debit),
            "credit" | "זכות" => Ok(Self::Credit),
            _ => Err(AccountError::UnknownSide(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountType {
    Asset,
    Liability,
    Equity,
    Income,
    Expense,
}

impl AccountType {
    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Liability => "liability",
            Self::Equity => "equity",
            Self::Income => "income",
            Self::Expense => "expense",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Asset => "נכס",
            Self::Liability => "התחייבות",
            Self::Equity => "הון",
            Self::Income => "הכנסה",
            Self::Expense => "הוצאה",
        }
    }

    /// The side on which an account of this type normally grows.
    pub fn normal_side(self) -> Side {
        match self {
            Self::Asset | Self::Expense => Side::Debit,
            Self::Liability | Self::Equity | Self::Income => Side::Credit,
        }
    }
}

impl FromStr for AccountType {
    type Err = AccountError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "asset" | "נכס" => Ok(Self::Asset),
            "liability" | "התחייבות" => Ok(Self::Liability),
            "equity" | "הון" => Ok(Self::Equity),
            "income" | "הכנסה" => Ok(Self::Income),
            "expense" | "הוצאה" => Ok(Self::Expense),
            _ => Err(AccountError::UnknownType(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// קוד חשבון, chosen by the bookkeeper and unique within a book.
    pub code: u32,
    pub name: String,
    pub side: Side,
    pub kind: AccountType,
    /// קוד מיון
    pub sort_code: Option<u32>,
    /// קוד מע"מ
    pub vat_code: Option<u32>,
    /// סעיף דוח
    pub report_section: String,
}

impl Account {
    pub fn validate(&self) -> Result<(), AccountError> {
        if self.code == 0 {
            return Err(AccountError::ZeroCode);
        }
        if self.name.trim().is_empty() {
            return Err(AccountError::EmptyName);
        }
        Ok(())
    }
}
