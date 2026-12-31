//! Bank statements (דפי בנק): rows of a bank account and reading them from CSV. Amounts are in
//! agorot.

use chrono::{Datelike, NaiveDate};

use crate::money::parse_agorot;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BankError {
    #[error("קוד בנק לא מוכר: {0}")]
    UnknownBank(u32),
    #[error("חשבון הבנק אינו פעיל, ולכן לא קולטים אליו שורות")]
    Inactive,
    #[error("סכום בשורת דף בנק חייב להיות שונה מאפס")]
    ZeroAmount,
    #[error("תאריך לא תקין: {0} (YYYY-MM-DD או DD/MM/YYYY)")]
    Date(String),
    #[error("שורה עם סכום גם בחובה וגם בזכות")]
    BothSides,
    #[error("אין קליטת דף בנק מספר {0}")]
    UnknownIntake(i64),
    #[error("אי אפשר לבטל את הקליטה: יש בה {0} שורות מותאמות. יש לבטל קודם את ההתאמות")]
    IntakeMatched(u32),
    #[error("סכום לא תקין: {0} (שקלים עם סימן, עד שתי ספרות אחרי הנקודה)")]
    Amount(String),
    #[error("מספר העמודות ({found}) שונה ממספר הכותרות ({expected})")]
    FieldCount { expected: usize, found: usize },
    #[error("מרכאות לא תקינות")]
    Quote,
    #[error("הקובץ ריק")]
    EmptyFile,
    #[error("חסרה עמודת {0} בשורת הכותרות")]
    MissingColumn(&'static str),
    #[error("עמודת {0} מופיעה יותר מפעם אחת")]
    DuplicateColumn(&'static str),
}

/// One movement on a bank statement. A positive amount is money into the account (credit,
/// זכות), a negative one is money out of it (debit, חובה).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementEntry {
    pub value_date: NaiveDate,
    pub amount: i64,
    pub reference: String,
    pub description: String,
}

/// A data line of the file, by the number of its first physical line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementLine {
    pub line: usize,
    pub entry: Result<StatementEntry, BankError>,
}

const COLUMNS: [(&str, &[&str]); 4] = [
    ("תאריך", &["תאריך", "תאריך ערך", "date"]),
    ("סכום", &["סכום", "amount"]),
    ("אסמכתא", &["אסמכתא", "reference", "ref"]),
    ("תיאור", &["תיאור", "פרטים", "description"]),
];

/// Reads a CSV file whose first line names the columns, in any order. Date and amount are
/// required. Blank lines are skipped; every other line is returned, good or bad.
pub fn parse_statement(text: &str) -> Result<Vec<StatementLine>, BankError> {
    let mut records = records(text.strip_prefix('\u{feff}').unwrap_or(text)).into_iter();
    let (_, header) = records.next().ok_or(BankError::EmptyFile)?;
    let header = header?;
    let mut positions = [None; 4];
    for (position, title) in header.iter().enumerate() {
        let title = title.trim().to_lowercase();
        let known = COLUMNS
            .iter()
            .position(|(_, names)| names.contains(&title.as_str()));
        if let Some(column) = known
            && positions[column].replace(position).is_some()
        {
            return Err(BankError::DuplicateColumn(COLUMNS[column].0));
        }
    }
    let [date, amount, reference, description] = positions;
    let date = date.ok_or(BankError::MissingColumn(COLUMNS[0].0))?;
    let amount = amount.ok_or(BankError::MissingColumn(COLUMNS[1].0))?;

    let lines = records.map(|(line, fields)| {
        let entry = fields.and_then(|fields| {
            if fields.len() != header.len() {
                return Err(BankError::FieldCount {
                    expected: header.len(),
                    found: fields.len(),
                });
            }
            let optional = |position: Option<usize>| {
                position.map_or_else(String::new, |at| fields[at].trim().to_owned())
            };
            Ok(StatementEntry {
                value_date: parse_value_date(&fields[date])?,
                amount: parse_signed(&fields[amount])?,
                reference: optional(reference),
                description: optional(description),
            })
        });
        StatementLine { line, entry }
    });
    Ok(lines.collect())
}

fn parse_value_date(text: &str) -> Result<NaiveDate, BankError> {
    let text = text.trim();
    let format = if text.contains('/') {
        "%d/%m/%Y"
    } else {
        "%Y-%m-%d"
    };
    NaiveDate::parse_from_str(text, format)
        .ok()
        // chrono reads `01/03/26` as the year 26.
        .filter(|date| date.year() >= 1900)
        .ok_or_else(|| BankError::Date(text.to_owned()))
}

/// Shekels with an optional leading sign, for example `-1250.50`.
pub fn parse_signed(text: &str) -> Result<i64, BankError> {
    let text = text.trim();
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let agorot = parse_agorot(unsigned).map_err(|_| BankError::Amount(text.to_owned()))?;
    if agorot == 0 {
        return Err(BankError::ZeroAmount);
    }
    Ok(sign * agorot)
}

type Record = (usize, Result<Vec<String>, BankError>);

/// Splits CSV text into records. A quoted field may hold commas, doubled quotes and line
/// breaks. A badly quoted record spoils only the line that opened it.
fn records(text: &str) -> Vec<Record> {
    let lines: Vec<&str> = text.lines().collect();
    let mut records = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        if lines[start].trim().is_empty() {
            start += 1;
            continue;
        }
        let mut end = start;
        let mut joined = lines[start].to_owned();
        while is_open(&joined) && end + 1 < lines.len() {
            end += 1;
            joined.push('\n');
            joined.push_str(lines[end]);
        }
        let parsed = if is_open(&joined) {
            Err(BankError::Quote)
        } else {
            fields(&joined)
        };
        // A stray quote must not swallow the good lines that follow it.
        if parsed.is_err() {
            end = start;
        }
        records.push((start + 1, parsed));
        start = end + 1;
    }
    records
}

/// Whether the text ends inside a quoted field. Only a quote at the start of a field opens one.
fn is_open(record: &str) -> bool {
    let mut quoted = false;
    let mut field_start = true;
    let mut chars = record.chars().peekable();
    while let Some(next) = chars.next() {
        if quoted {
            quoted = next != '"' || chars.next_if_eq(&'"').is_some();
        } else {
            quoted = next == '"' && field_start;
            field_start = next == ',';
        }
    }
    quoted
}

fn fields(record: &str) -> Result<Vec<String>, BankError> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = record.chars().peekable();
    let mut quoted = false;
    while let Some(next) = chars.next() {
        match next {
            '"' if quoted => {
                if chars.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else if chars.peek().is_none_or(|&after| after == ',') {
                    quoted = false;
                } else {
                    return Err(BankError::Quote);
                }
            }
            '"' if field.is_empty() => quoted = true,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            // A quote inside an unquoted field is ordinary text, as in `בע"מ`.
            other => field.push(other),
        }
    }
    fields.push(field);
    Ok(fields)
}
