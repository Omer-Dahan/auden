//! Reads the fixed width files of חשבשבת: movements (`MOVEIN.DAT`, in its short and detailed
//! layouts) and account cards (`HESHIN.DAT`, laid out by `HESHIN.PRM`).
//!
//! A file that cannot be read is refused, naming the record. A movement that can be read but
//! does not add up gives blocking issues.
//!
//! `HESHIN.PRM` holds the record size on its first line, and on line n the position of field n
//! of the published table: either the 1 based first position, or the first and last positions.
//! Zero or an empty line means the field is absent. Only the account key (line 2, 15
//! characters), the name (line 3, 50) and the sort code (line 4, 9) are read.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use auden_core::account::{Account, AccountType, Side};
use auden_core::import::{Digest, ImportBatch, Issue, Row, Section, Severity, Source};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::money::{format_agorot, parse_agorot};
use chrono::NaiveDate;

use crate::encoding::{self, Charset};
use crate::table::TextEncoding;

const SYSTEM: &str = "heshbon";
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const SHORT_LENGTH: usize = 90;
const DETAILED_LENGTH: usize = 180;
const PARAMETER_FILE: &str = "HESHIN.PRM";
/// Lines 38 to 55 of the parameter file describe optional fields and may be left out.
const REQUIRED_PARAMETER_LINES: usize = 37;

#[derive(Debug, thiserror::Error)]
pub enum HeshbonError {
    #[error("אי אפשר לקרוא את {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("הקובץ {0} גדול מדי")]
    TooLarge(String),
    #[error("לא נמצא קובץ הפרמטרים {0} בתיקייה של קובץ הכרטיסים")]
    MissingFile(&'static str),
    #[error(
        "הקובץ {file} אינו קובץ תנועות של חשבשבת: ברשומה 1 אורך של {length} תווים או מבנה \
         שאינו רשומת פתיחה"
    )]
    UnknownFormat { file: String, length: usize },
    #[error("הקובץ {file} פגום ברשומה {record}: {reason}")]
    Corrupt {
        file: String,
        record: usize,
        reason: String,
    },
    #[error(
        "הקובץ {file}: ברשומה 1 (רשומת הפתיחה) הוצהרו {declared} תנועות ונמצאו {found} \
         (הרשומה האחרונה היא {last})"
    )]
    Count {
        file: String,
        declared: usize,
        found: usize,
        last: usize,
    },
    #[error("קובץ הפרמטרים HESHIN.PRM פגום בשורה {line}: {reason}")]
    Parameters { line: usize, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    ShortMovements,
    DetailedMovements,
    Accounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub batch: ImportBatch,
    /// Found while reading. `ImportBatch::validate` is separate.
    pub issues: Vec<Issue>,
    pub summary: Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub layout: Layout,
    /// The encoding the text was decoded with.
    pub encoding: TextEncoding,
    /// Movements or account cards found.
    pub records: usize,
}

/// A closing record, which some exports add, has this in every amount slot.
const TRAILER_AMOUNT: &str = "999999999999";

/// DOS exports write Hebrew in CP862 and Windows ones in Windows-1255. The two keep the
/// letters in different byte ranges, so the more frequent range tells them apart.
fn detect(bytes: &[u8]) -> TextEncoding {
    let count = |from, to| bytes.iter().filter(|&&b| b >= from && b <= to).count();
    if count(0x80, 0x9A) > count(0xE0, 0xFA) {
        TextEncoding::Cp862
    } else {
        TextEncoding::Windows1255
    }
}

/// Reads a `MOVEIN.DAT`. The layout is told by the record length. The encoding is told by the
/// text unless `encoding` says otherwise.
pub fn read_movements(
    path: &Path,
    encoding: Option<TextEncoding>,
) -> Result<Reading, HeshbonError> {
    let file = File::load(path)?;
    let encoding = encoding.unwrap_or_else(|| detect(&file.bytes));
    let raw = file.lines();
    let first = raw.first().copied().unwrap_or_default();
    let length = first.len();
    let unknown = |length| HeshbonError::UnknownFormat {
        file: file.name.clone(),
        length,
    };
    // The length counts characters, and UTF-8 spends two bytes on a Hebrew letter.
    let opening = file.record(1, first, encoding)?;
    let size = opening.chars.len();
    let layout = match size {
        SHORT_LENGTH => Layout::ShortMovements,
        DETAILED_LENGTH => Layout::DetailedMovements,
        _ => return Err(unknown(length)),
    };
    let declared = opening.opening_count().ok_or_else(|| unknown(size))?;

    let mut reader = Reader::new();
    reader.digest(&opening);
    let mut found = raw.len() - 1;
    for (index, bytes) in raw.iter().enumerate().skip(1) {
        let record = file.record(index + 1, bytes, encoding)?;
        record.expect_length(size)?;
        reader.digest(&record);
        if index == raw.len() - 1 && record.is_trailer(layout) {
            found -= 1;
            continue;
        }
        let movement = if layout == Layout::ShortMovements {
            Movement::short(&record)?
        } else {
            Movement::detailed(&record)?
        };
        reader.movement(record.number, movement);
    }
    if declared != 0 && declared != found {
        return Err(HeshbonError::Count {
            file: file.name.clone(),
            declared,
            found,
            last: raw.len(),
        });
    }
    Ok(reader.finish(layout, encoding, found))
}

/// Reads a `HESHIN.DAT` by the `HESHIN.PRM` that stands next to it.
pub fn read_accounts(path: &Path, encoding: Option<TextEncoding>) -> Result<Reading, HeshbonError> {
    let parameters = Parameters::load(path)?;
    let file = File::load(path)?;
    let encoding = encoding.unwrap_or_else(|| detect(&file.bytes));
    let mut reader = Reader::new();
    let raw = file.lines();
    for (index, bytes) in raw.iter().enumerate() {
        let record = file.record(index + 1, bytes, encoding)?;
        record.expect_length(parameters.size)?;
        reader.digest(&record);
        reader.account(&record, &parameters);
    }
    Ok(reader.finish(Layout::Accounts, encoding, raw.len()))
}

struct File {
    name: String,
    bytes: Vec<u8>,
}

impl File {
    fn load(path: &Path) -> Result<Self, HeshbonError> {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let failed = |source| HeshbonError::Io {
            path: path.to_owned(),
            source,
        };
        if fs::metadata(path).map_err(failed)?.len() > MAX_FILE_BYTES {
            return Err(HeshbonError::TooLarge(name));
        }
        let bytes = fs::read(path).map_err(failed)?;
        if bytes.is_empty() {
            return Err(HeshbonError::Corrupt {
                file: name,
                record: 1,
                reason: "הקובץ ריק".to_owned(),
            });
        }
        Ok(Self { name, bytes })
    }

    /// The records with their CR+LF, which is part of their length.
    fn lines(&self) -> Vec<&[u8]> {
        // DOS programs may close a text file with an end of file mark.
        let bytes = self.bytes.strip_suffix(b"\x1A").unwrap_or(&self.bytes);
        bytes.split_inclusive(|&byte| byte == b'\n').collect()
    }

    fn record(
        &self,
        number: usize,
        bytes: &[u8],
        encoding: TextEncoding,
    ) -> Result<Record<'_>, HeshbonError> {
        let text = match encoding {
            TextEncoding::Utf8 | TextEncoding::Utf8Bom => encoding::decode(bytes, Charset::Utf8),
            TextEncoding::Windows1255 => bytes.iter().map(|&b| encoding::cp1255(b)).collect(),
            TextEncoding::Iso8859_8 => encoding::decode(bytes, Charset::Iso8859_8),
            // Stray drawing characters turn up in free text. An amount or a date that holds
            // one is still refused.
            TextEncoding::Cp862 => Some(
                bytes
                    .iter()
                    .map(|&b| {
                        encoding::decode(&[b], Charset::Cp862)
                            .and_then(|text| text.chars().next())
                            .unwrap_or(char::REPLACEMENT_CHARACTER)
                    })
                    .collect(),
            ),
        };
        let corrupt = |reason: &str| HeshbonError::Corrupt {
            file: self.name.clone(),
            record: number,
            reason: reason.to_owned(),
        };
        let text = text.ok_or_else(|| corrupt("תו שאינו קיים בקידוד הקובץ"))?;
        Ok(Record {
            file: &self.name,
            number,
            chars: text.chars().collect(),
        })
    }
}

/// One record. Positions are 1 based and counted in characters.
struct Record<'a> {
    file: &'a str,
    number: usize,
    chars: Vec<char>,
}

impl Record<'_> {
    fn corrupt(&self, reason: impl Into<String>) -> HeshbonError {
        HeshbonError::Corrupt {
            file: self.file.to_owned(),
            record: self.number,
            reason: reason.into(),
        }
    }

    fn expect_length(&self, length: usize) -> Result<(), HeshbonError> {
        if self.chars.len() != length || !self.chars.ends_with(&['\r', '\n']) {
            return Err(self.corrupt(format!(
                "אורך הרשומה {} תווים במקום {length} כולל סוף שורה (CR+LF)",
                self.chars.len()
            )));
        }
        Ok(())
    }

    fn text(&self, start: usize, length: usize) -> String {
        let field: String = self.chars.iter().skip(start - 1).take(length).collect();
        field.trim().to_owned()
    }

    fn is_trailer(&self, layout: Layout) -> bool {
        let slots: &[usize] = match layout {
            Layout::ShortMovements => &[39, 76],
            _ => &[83, 95, 107, 119, 131, 143, 155, 167],
        };
        slots
            .iter()
            .all(|&start| self.text(start, 12) == TRAILER_AMOUNT)
    }

    /// The movement count of an opening record, `None` when this is not such a record.
    fn opening_count(&self) -> Option<usize> {
        let body = self.chars.strip_suffix(&['\r', '\n'])?;
        let (count, rest) = body.split_at_checked(3)?;
        if rest.iter().any(|&c| c != ' ') {
            return None;
        }
        let count: String = count.iter().collect();
        let digits = count.trim();
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())
            .flatten()
    }

    /// A shekel or foreign amount in agorot. Blank is zero.
    fn amount(&self, start: usize) -> Result<i64, HeshbonError> {
        let field = self.text(start, 12);
        if field.is_empty() {
            return Ok(0);
        }
        let (sign, digits) = match field.strip_prefix('-') {
            Some(digits) => (-1, digits),
            None => (1, field.strip_prefix('+').unwrap_or(&field)),
        };
        // Programs write `.50` for half a shekel.
        let digits = if digits.starts_with('.') {
            format!("0{digits}")
        } else {
            digits.to_owned()
        };
        parse_agorot(&digits)
            .map(|value| sign * value)
            .map_err(|_| self.corrupt(format!("סכום לא תקין בעמדה {start}")))
    }

    /// A DDMMYY date. `None` when the field is blank or zeros.
    fn date(&self, start: usize) -> Result<Option<NaiveDate>, HeshbonError> {
        let field = self.text(start, 6);
        if field.bytes().all(|b| b == b'0') {
            return Ok(None);
        }
        let invalid = || self.corrupt(format!("תאריך לא תקין בעמדה {start}"));
        if field.len() != 6 || !field.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        let value: u32 = field.parse().map_err(|_| invalid())?;
        let (day, month, year) = (value / 10_000, value / 100 % 100, value % 100);
        let century = if year < 70 { 2000 } else { 1900 };
        i32::try_from(century + year)
            .ok()
            .and_then(|year| NaiveDate::from_ymd_opt(year, month, day))
            .map(Some)
            .ok_or_else(invalid)
    }
}

/// One side of a movement: an account key and the shekels posted to it.
struct Posting {
    side: Side,
    account: String,
    amount: i64,
    foreign: i64,
}

struct Movement {
    date: NaiveDate,
    reference: String,
    details: String,
    postings: Vec<Posting>,
}

impl Movement {
    fn short(record: &Record<'_>) -> Result<Self, HeshbonError> {
        // One amount serves both accounts.
        let amount = record.amount(39)?;
        let foreign = record.amount(76)?;
        let posting = |side, start| Posting {
            side,
            account: record.text(start, 8),
            amount,
            foreign,
        };
        Ok(Self {
            date: movement_date(record, 22, 33)?,
            reference: record.text(17, 5),
            details: record.text(54, 22),
            postings: vec![posting(Side::Debit, 1), posting(Side::Credit, 9)],
        })
    }

    fn detailed(record: &Record<'_>) -> Result<Self, HeshbonError> {
        // Side, then the positions of the account key, the shekels and the foreign amount.
        let slots = [
            (Side::Debit, 51, 83, 131),
            (Side::Debit, 59, 95, 143),
            (Side::Credit, 67, 107, 155),
            (Side::Credit, 75, 119, 167),
        ];
        let mut postings = Vec::new();
        for (side, account, amount, foreign) in slots {
            postings.push(Posting {
                side,
                account: record.text(account, 8),
                amount: record.amount(amount)?,
                foreign: record.amount(foreign)?,
            });
        }
        Ok(Self {
            date: movement_date(record, 9, 20)?,
            reference: record.text(4, 5),
            details: record.text(29, 22),
            postings,
        })
    }
}

/// The document date, or the value date of a movement without one.
fn movement_date(
    record: &Record<'_>,
    document: usize,
    value: usize,
) -> Result<NaiveDate, HeshbonError> {
    let value = record.date(value)?;
    record
        .date(document)?
        .or(value)
        .ok_or_else(|| record.corrupt("חסר תאריך אסמכתא"))
}

/// An account key of zeros is an empty one.
fn is_blank(key: &str) -> bool {
    key.bytes().all(|b| b == b'0')
}

fn account_code(key: &str) -> Option<u32> {
    key.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| key.parse().ok())
        .flatten()
        .filter(|&code| code > 0)
}

struct Parameters {
    /// Characters of a record, CR+LF included.
    size: usize,
    key: (usize, usize),
    name: (usize, usize),
    sort_code: Option<(usize, usize)>,
}

impl Parameters {
    fn load(data: &Path) -> Result<Self, HeshbonError> {
        let folder = match data.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        };
        let failed = |source| HeshbonError::Io {
            path: folder.to_owned(),
            source,
        };
        for entry in fs::read_dir(folder).map_err(failed)? {
            let path = entry.map_err(failed)?.path();
            if path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(PARAMETER_FILE))
            {
                let file = File::load(&path)?;
                return Self::parse(&String::from_utf8_lossy(&file.bytes));
            }
        }
        Err(HeshbonError::MissingFile(PARAMETER_FILE))
    }

    fn parse(text: &str) -> Result<Self, HeshbonError> {
        let lines: Vec<&str> = text.trim_end_matches('\x1A').lines().collect();
        let refuse = |line, reason: &str| HeshbonError::Parameters {
            line,
            reason: reason.to_owned(),
        };
        if lines.len() < REQUIRED_PARAMETER_LINES {
            return Err(refuse(lines.len() + 1, "הקובץ קצר מדי וחסרות בו שורות"));
        }
        let size = lines[0]
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&size| size > 2)
            .ok_or_else(|| refuse(1, "אורך הרשומה אינו מספר תקין"))?;
        let field = |line: usize, width: usize| {
            let invalid = || refuse(line, "מיקום שדה לא תקין");
            let numbers = lines[line - 1]
                .split([' ', '\t', ','])
                .filter(|part| !part.is_empty())
                .map(|part| part.parse::<usize>().map_err(|_| invalid()))
                .collect::<Result<Vec<_>, _>>()?;
            let (first, last) = match numbers[..] {
                [] | [0] | [0, 0] => return Ok(None),
                [first] => (first, first.saturating_add(width - 1)),
                [first, last] => (first, last),
                _ => return Err(invalid()),
            };
            if first == 0 || last < first || last > size - 2 {
                return Err(refuse(line, "השדה חורג מאורך הרשומה"));
            }
            Ok(Some((first, last - first + 1)))
        };
        Ok(Self {
            size,
            key: field(2, 15)?.ok_or_else(|| refuse(2, "חסר מיקום של מפתח החשבון"))?,
            name: field(3, 50)?.ok_or_else(|| refuse(3, "חסר מיקום של שם החשבון"))?,
            sort_code: field(4, 9)?,
        })
    }
}

struct Reader {
    batch: ImportBatch,
    issues: Vec<Issue>,
    digest: Digest,
    /// Movements seen per reference, which numbers them.
    numbers: BTreeMap<String, u32>,
}

impl Reader {
    fn new() -> Self {
        Self {
            batch: ImportBatch::default(),
            issues: Vec::new(),
            digest: Digest::default(),
            numbers: BTreeMap::new(),
        }
    }

    fn digest(&mut self, record: &Record<'_>) {
        let text: String = record.chars.iter().collect();
        self.digest.add(&text);
    }

    fn issue(
        &mut self,
        section: Section,
        key: &str,
        severity: Severity,
        message: impl Into<String>,
    ) {
        self.issues.push(Issue {
            section,
            key: key.to_owned(),
            severity,
            message: message.into(),
        });
    }

    fn movement(&mut self, record: usize, movement: Movement) {
        let reference = if movement.reference.is_empty() {
            format!("רשומה {record}")
        } else {
            movement.reference
        };
        let number = self.numbers.entry(reference.clone()).or_default();
        *number += 1;
        let number = *number;
        let key = format!("{}:{reference}:{number}", movement.date);

        let mut problems = Vec::new();
        let mut lines = Vec::new();
        let (mut debit, mut credit) = (0_i64, 0_i64);
        for posting in &movement.postings {
            match posting.side {
                Side::Debit => debit += posting.amount,
                Side::Credit => credit += posting.amount,
            }
        }
        for (side, label) in [(Side::Debit, "חובה"), (Side::Credit, "זכות")] {
            let mut of_side = movement.postings.iter().filter(|p| p.side == side);
            if of_side.clone().all(|p| is_blank(&p.account)) {
                problems.push(format!("חסר חשבון {label}"));
            } else if of_side.any(|p| is_blank(&p.account) && p.amount != 0) {
                problems.push(format!("יש סכום {label} בלי חשבון"));
            }
        }
        if movement.postings.iter().all(|p| p.amount == 0) {
            problems.push("חסר סכום".to_owned());
        } else if debit != credit {
            problems.push(format!(
                "התנועה אינה מאוזנת: חובה {}, זכות {}",
                format_agorot(debit),
                format_agorot(credit)
            ));
        }
        for posting in &movement.postings {
            if is_blank(&posting.account) || posting.amount == 0 {
                continue;
            }
            let code = account_code(&posting.account);
            if code.is_none() {
                // The key itself is free text in a foreign file, so it is not quoted.
                problems.push("מפתח החשבון אינו מספר".to_owned());
            }
            // A negative amount is the same line on the other side.
            let side = match (posting.side, posting.amount < 0) {
                (Side::Debit, false) | (Side::Credit, true) => Side::Debit,
                _ => Side::Credit,
            };
            lines.push(JournalLine {
                account: code.unwrap_or(0),
                side,
                amount: posting.amount.abs(),
                project: None,
                value_date: None,
                second_reference: None,
                sort_code: None,
            });
        }
        for problem in problems {
            let message = format!("רשומה {record}: {problem}");
            self.issue(Section::Entry, &key, Severity::Blocking, message);
        }
        if movement.postings.iter().any(|p| p.foreign != 0) {
            let message = format!("רשומה {record}: סכום המט\"ח אינו נשמר, נרשם הסכום בשקלים");
            self.issue(Section::Entry, &key, Severity::Warning, message);
        }
        self.batch.entries.push(Row {
            key,
            value: JournalEntry {
                date: movement.date,
                reference,
                number,
                description: movement.details,
                status: EntryStatus::Open,
                lines,
            },
        });
    }

    fn account(&mut self, record: &Record<'_>, parameters: &Parameters) {
        let read = |(start, length)| record.text(start, length);
        let key = read(parameters.key);
        let code = account_code(&key);
        if code.is_none() {
            let message = format!(
                "רשומה {}: מפתח החשבון אינו מספר, ואי אפשר ליצור ממנו קוד חשבון",
                record.number
            );
            self.issue(Section::Account, &key, Severity::Blocking, message);
        }
        let kind = AccountType::Asset;
        let message = format!(
            "סוג החשבון אינו מופיע בקובץ ונקבע כ{}. יש לבדוק",
            kind.label()
        );
        self.issue(Section::Account, &key, Severity::Warning, message);
        self.batch.accounts.push(Row {
            key,
            value: Account {
                code: code.unwrap_or(0),
                name: read(parameters.name),
                side: kind.normal_side(),
                kind,
                sort_code: None,
                vat_code: None,
                // The book's sort codes carry a VAT class that the file does not, so the
                // source sort code is kept as the report section.
                report_section: parameters.sort_code.map(read).unwrap_or_default(),
            },
        });
    }

    fn finish(mut self, layout: Layout, encoding: TextEncoding, records: usize) -> Reading {
        self.batch.source = Source {
            system: SYSTEM.to_owned(),
            fingerprint: self.digest.hex(),
        };
        Reading {
            batch: self.batch,
            issues: self.issues,
            summary: Summary {
                layout,
                encoding,
                records,
            },
        }
    }
}
