//! Money is held as whole agorot in an `i64`. These convert to and from shekel text.

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("סכום לא תקין: {0} (שקלים, עד שתי ספרות אחרי הנקודה)")]
pub struct AmountError(pub String);

/// Parses an unsigned amount in shekels, such as `1250` or `1250.5`, into agorot.
pub fn parse_agorot(input: &str) -> Result<i64, AmountError> {
    let invalid = || AmountError(input.to_owned());
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (shekels, fraction) = match input.trim().split_once('.') {
        Some((shekels, fraction)) if digits(fraction) && fraction.len() <= 2 => (shekels, fraction),
        Some(_) => return Err(invalid()),
        None => (input.trim(), ""),
    };
    if !digits(shekels) {
        return Err(invalid());
    }
    let shekels: i64 = shekels.parse().map_err(|_| invalid())?;
    let agorot: i64 = format!("{fraction:0<2}").parse().map_err(|_| invalid())?;
    shekels
        .checked_mul(100)
        .and_then(|value| value.checked_add(agorot))
        .ok_or_else(invalid)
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
