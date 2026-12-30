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
    #[error(
        "שדה לא מוכר: {0} (אפשרי: name, type, id-number, address, city, contact, phone, email, payment-days, withholding, active, vat-dealer)"
    )]
    UnknownField(String),
    #[error("ערך לא תקין בשדה {field}: {value}")]
    FieldValue { field: &'static str, value: String },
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

/// A ת"ז or ח.פ. A typed one has a correct check digit and is held as 9 digits; one imported
/// with a wrong digit is kept as its source wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxId(String);

impl TaxId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Reads a number recorded by another program or already stored. Only the length and the
    /// digits are demanded; see [`Self::has_valid_check_digit`].
    pub fn from_source(input: &str) -> Result<Self, CustomerError> {
        let input = input.trim();
        if !matches!(input.len(), 8 | 9) || !input.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CustomerError::TaxIdLength);
        }
        let padded = format!("{input:0>9}");
        Ok(Self(if has_valid_check_digit(&padded) {
            padded
        } else {
            input.to_owned()
        }))
    }

    pub fn has_valid_check_digit(&self) -> bool {
        has_valid_check_digit(&format!("{:0>9}", self.0))
    }
}

impl FromStr for TaxId {
    type Err = CustomerError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let id = Self::from_source(input)?;
        if !id.has_valid_check_digit() {
            return Err(CustomerError::TaxIdCheckDigit(id.0));
        }
        Ok(id)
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

    /// The tax withheld from a payment of `gross` agorot, VAT included, rounded half up.
    pub fn withheld_from(self, gross: i64) -> i64 {
        let full = i128::from(Self::MAX);
        let withheld = (i128::from(gross) * i128::from(self.0) + full / 2) / full;
        // Never more than `gross`, since the rate is at most 100%.
        withheld as i64
    }

    /// The payment before withholding, when `net` is what actually arrived. Rounding can leave
    /// two amounts an agora apart with the same net, so `expected` (what the payment is meant to
    /// close) wins when it fits. `None` when the rate leaves nothing to arrive.
    pub fn gross_of(self, net: i64, expected: i64) -> Option<i64> {
        if expected >= net && expected - self.withheld_from(expected) == net {
            return Some(expected);
        }
        let kept = i128::from(Self::MAX - self.0);
        if kept == 0 {
            return None;
        }
        let gross = (i128::from(net) * i128::from(Self::MAX) + kept / 2) / kept;
        i64::try_from(gross).ok()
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
    /// Whether the customer is a licensed VAT dealer; `None` when the card does not say.
    pub vat_dealer: Option<bool>,
}

impl Customer {
    /// Sets one field from its text, as typed in a table cell. Returns the stored field name
    /// with the old and the new text.
    pub fn set_field(
        &mut self,
        field: &str,
        value: &str,
    ) -> Result<(&'static str, String, String), CustomerError> {
        let value = value.trim();
        let name = [
            "name",
            "type",
            "id-number",
            "address",
            "city",
            "contact",
            "phone",
            "email",
            "payment-days",
            "withholding",
            "active",
            "vat-dealer",
        ]
        .into_iter()
        .find(|name| *name == field.trim())
        .ok_or_else(|| CustomerError::UnknownField(field.to_owned()))?;
        let old = self.field_text(name);
        let invalid = || CustomerError::FieldValue {
            field: name,
            value: value.to_owned(),
        };
        match name {
            "name" if value.is_empty() => return Err(CustomerError::EmptyName),
            "name" => self.name = value.to_owned(),
            "type" => self.kind = value.parse()?,
            "id-number" => {
                self.tax_id = (!value.is_empty()).then(|| value.parse()).transpose()?;
            }
            "address" => self.address = value.to_owned(),
            "city" => self.city = value.to_owned(),
            "contact" => self.contact = value.to_owned(),
            "phone" => self.phone = value.to_owned(),
            "email" => self.email = value.to_owned(),
            "payment-days" => self.payment_days = value.parse().map_err(|_| invalid())?,
            "withholding" => self.withholding = value.parse()?,
            "vat-dealer" => {
                self.vat_dealer = (!value.is_empty())
                    .then(|| parse_yes_no(value).ok_or_else(invalid))
                    .transpose()?;
            }
            _ => self.active = parse_yes_no(value).ok_or_else(invalid)?,
        }
        Ok((name, old, self.field_text(name)))
    }

    fn field_text(&self, name: &str) -> String {
        match name {
            "name" => self.name.clone(),
            "type" => self.kind.label().to_owned(),
            "id-number" => self
                .tax_id
                .as_ref()
                .map_or_else(String::new, |id| id.as_str().to_owned()),
            "address" => self.address.clone(),
            "city" => self.city.clone(),
            "contact" => self.contact.clone(),
            "phone" => self.phone.clone(),
            "email" => self.email.clone(),
            "payment-days" => self.payment_days.to_string(),
            "withholding" => self.withholding.to_string(),
            "vat-dealer" => self.vat_dealer.map_or("", yes_no).to_owned(),
            _ => yes_no(self.active).to_owned(),
        }
    }
}

fn parse_yes_no(value: &str) -> Option<bool> {
    match value {
        "yes" | "כן" => Some(true),
        "no" | "לא" => Some(false),
        _ => None,
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "כן" } else { "לא" }
}
