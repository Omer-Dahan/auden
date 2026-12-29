//! Money is held as whole agorot in an `i64`. These convert to and from shekel text.
//! Foreign currencies and their daily exchange rates into shekels are here too.

use chrono::NaiveDate;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("סכום לא תקין: {0} (שקלים, עד שתי ספרות אחרי הנקודה)")]
pub struct AmountError(pub String);

/// The largest amount a document, receipt or journal line may hold: ten billion shekels.
pub const MAX_AMOUNT: i64 = 1_000_000_000_000;

/// Parses an unsigned amount in shekels, such as `1250` or `1250.5`, into agorot.
pub fn parse_agorot(input: &str) -> Result<i64, AmountError> {
    parse_fixed(input, 2).ok_or_else(|| AmountError(input.to_owned()))
}

/// An unsigned decimal with up to `places` digits after the point, scaled by `10^places`.
fn parse_fixed(input: &str, places: usize) -> Option<i64> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = match input.trim().split_once('.') {
        Some((whole, fraction)) if digits(fraction) && fraction.len() <= places => {
            (whole, fraction)
        }
        Some(_) => return None,
        None => (input.trim(), ""),
    };
    if !digits(whole) {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction: i64 = format!("{fraction:0<places$}").parse().ok()?;
    whole
        .checked_mul(10_i64.pow(u32::try_from(places).ok()?))?
        .checked_add(fraction)
}

/// Shekels with two decimals, for example `-1250.50`.
pub fn format_agorot(agorot: i64) -> String {
    let sign = if agorot < 0 { "-" } else { "" };
    let value = agorot.unsigned_abs();
    format!("{sign}{}.{:02}", value / 100, value % 100)
}

/// Shekels as displayed and printed, for example `-₪1,250.50`.
pub fn format_ils(agorot: i64) -> String {
    let sign = if agorot < 0 { "-" } else { "" };
    let value = agorot.unsigned_abs();
    let digits = (value / 100).to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{sign}₪{grouped}.{:02}", value % 100)
}

/// A foreign currency that has a daily rate into shekels.
#[derive(Debug, PartialEq, Eq)]
pub struct Currency {
    /// ISO 4217 code.
    pub code: &'static str,
    pub name: &'static str,
}

const fn currency(code: &'static str, name: &'static str) -> Currency {
    Currency { code, name }
}

/// The currency codes list, ordered by code.
pub const CURRENCIES: &[Currency] = &[
    currency("AUD", "דולר אוסטרלי"),
    currency("CAD", "דולר קנדי"),
    currency("CHF", "פרנק שוויצרי"),
    currency("CNY", "יואן סיני"),
    currency("DKK", "כתר דני"),
    currency("EGP", "לירה מצרית"),
    currency("EUR", "אירו"),
    currency("GBP", "לירה שטרלינג"),
    currency("JOD", "דינר ירדני"),
    currency("JPY", "ין יפני"),
    currency("NOK", "כתר נורווגי"),
    currency("SEK", "כתר שוודי"),
    currency("USD", "דולר ארה\"ב"),
    currency("ZAR", "ראנד דרום אפריקאי"),
];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RateError {
    #[error("קוד מטבע לא מוכר: {0}")]
    UnknownCurrency(String),
    #[error("שער לא תקין: {0} (מספר חיובי, עד שש ספרות אחרי הנקודה)")]
    Invalid(String),
    #[error("לא נקלט שער {code} לתאריך {}", .date.format("%d/%m/%Y"))]
    Missing { code: String, date: NaiveDate },
    #[error("כבר נקלט שער {code} לתאריך {}", .date.format("%d/%m/%Y"))]
    Duplicate { code: String, date: NaiveDate },
}

/// Looks a code up in [`CURRENCIES`], in either letter case.
pub fn find_currency(code: &str) -> Result<&'static Currency, RateError> {
    CURRENCIES
        .iter()
        .find(|currency| currency.code.eq_ignore_ascii_case(code.trim()))
        .ok_or_else(|| RateError::UnknownCurrency(code.to_owned()))
}

/// Shekels for one unit of a currency, held in millionths of a shekel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate(i64);

impl Rate {
    pub fn from_millionths(value: i64) -> Result<Self, RateError> {
        if value <= 0 {
            return Err(RateError::Invalid(value.to_string()));
        }
        Ok(Self(value))
    }

    pub fn millionths(self) -> i64 {
        self.0
    }
}

impl Rate {
    /// An amount of the foreign currency, in hundredths, as agorot. Halves round up.
    pub fn to_agorot(self, amount: i64) -> Result<i64, AmountError> {
        let agorot = (i128::from(amount) * i128::from(self.0) + 500_000).div_euclid(1_000_000);
        i64::try_from(agorot).map_err(|_| AmountError(format_agorot(amount)))
    }
}

/// Shekels with at least two decimals, for example `3.72` or `0.024567`.
impl std::fmt::Display for Rate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let fraction = format!("{:06}", self.0 % 1_000_000);
        let trimmed = fraction.trim_end_matches('0');
        write!(f, "{}.{trimmed:0<2}", self.0 / 1_000_000)
    }
}

impl std::str::FromStr for Rate {
    type Err = RateError;

    fn from_str(input: &str) -> Result<Self, RateError> {
        parse_fixed(input, 6)
            .and_then(|value| Self::from_millionths(value).ok())
            .ok_or_else(|| RateError::Invalid(input.to_owned()))
    }
}
