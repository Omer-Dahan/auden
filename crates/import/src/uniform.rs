//! Reads a uniform structure export (מבנה אחיד, version 1.31): `INI.TXT` and `BKMVDATA.TXT`.
//!
//! A file that cannot be read is refused. A file that can be read but does not add up gives
//! blocking issues. The format does not say what type an account is or whether a card is a
//! customer or a supplier, so both are inferred from balances and reported as warnings.
//!
//! The field positions below were written down without the official document at hand. Check
//! them against it before relying on this reader for a real export.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use auden_core::account::{Account, AccountType, Side};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentKind, DocumentLine};
use auden_core::import::{
    Digest, History, ImportBatch, ImportCustomerAccount, ImportDocument, ImportOpening,
    ImportReceipt, Issue, Row, Section, Severity, Source,
};
use auden_core::item::Item;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::money::format_agorot;
use auden_core::receipt::{Cheque, Payment, PaymentMethod};
use chrono::{Datelike, NaiveDate};

use crate::encoding::{self, Charset};

const SYSTEM_CONSTANT: &str = "&OF1.31&";
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const RECEIPT_TYPE: u32 = 400;
/// Record types of BKMVDATA that the INI file counts, with their length in characters.
const DATA_RECORDS: [(&str, usize); 6] = [
    ("C100", 444),
    ("D110", 339),
    ("D120", 222),
    ("B100", 317),
    ("B110", 376),
    ("M100", 298),
];
const HEADER_LENGTH: usize = 466;
const SUMMARY_LENGTH: usize = 19;
const OPENING_RECORD_LENGTH: usize = 95;
const CLOSING_RECORD_LENGTH: usize = 110;

#[derive(Debug, thiserror::Error)]
pub enum UniformError {
    #[error("לא נמצא הקובץ {0} בתיקייה. אם הוא דחוס (zip), יש לפתוח אותו קודם")]
    MissingFile(&'static str),
    #[error("אי אפשר לקרוא את {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("הקובץ {0} גדול מדי")]
    TooLarge(&'static str),
    #[error("זה לא קובץ במבנה אחיד 1.31: {0}")]
    NotUniform(&'static str),
    #[error("הקובץ {file} פגום בשורה {line}: {reason}")]
    Corrupt {
        file: &'static str,
        line: usize,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub batch: ImportBatch,
    /// Found while reading. `ImportBatch::validate` is separate.
    pub issues: Vec<Issue>,
    pub summary: Summary,
}

/// What the export says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub vat_number: String,
    pub business_name: String,
    /// The tax year of the export.
    pub year: i32,
    /// Data records found, by record type.
    pub records: Vec<(&'static str, usize)>,
}

/// Reads the folder that holds `INI.TXT` and `BKMVDATA.TXT`.
pub fn read(folder: &Path) -> Result<Reading, UniformError> {
    let ini = load(folder, "INI.TXT")?;
    let data = load(folder, "BKMVDATA.TXT")?;
    let mut digest = Digest::default();
    let mut decoded = Vec::new();
    let charset = charset(&ini, &data)?;
    for (file, bytes) in [("INI.TXT", &ini), ("BKMVDATA.TXT", &data)] {
        let text = encoding::decode(bytes, charset).ok_or(UniformError::Corrupt {
            file,
            line: 1,
            reason: "תו שאינו קיים בקידוד שהוצהר".to_owned(),
        })?;
        digest.add(&text);
        decoded.push(records(file, &text));
    }
    let data = decoded.pop().unwrap_or_default();
    let ini = decoded.pop().unwrap_or_default();

    let header = Header::read(&ini)?;
    let mut reader = Reader::new(&header, digest.hex());
    reader.collect(&data)?;
    reader.check_counts(&ini, &data)?;
    reader.accounts()?;
    reader.items()?;
    reader.entries()?;
    reader.documents()?;
    reader.cards()?;
    let records = DATA_RECORDS
        .iter()
        .map(|&(code, _)| (code, reader.of_type(code).len()))
        .collect();
    Ok(Reading {
        summary: Summary {
            vat_number: header.vat_number.clone(),
            business_name: header.business_name.clone(),
            year: header.year,
            records,
        },
        batch: reader.batch,
        issues: reader.issues,
    })
}

fn load(folder: &Path, name: &'static str) -> Result<Vec<u8>, UniformError> {
    let failed = |path: &Path, source| UniformError::Io {
        path: path.to_owned(),
        source,
    };
    for entry in fs::read_dir(folder).map_err(|err| failed(folder, err))? {
        let path = entry.map_err(|err| failed(folder, err))?.path();
        let matches = path
            .file_name()
            .is_some_and(|found| found.eq_ignore_ascii_case(name));
        if !matches {
            continue;
        }
        let size = fs::metadata(&path).map_err(|err| failed(&path, err))?.len();
        if size > MAX_FILE_BYTES {
            return Err(UniformError::TooLarge(name));
        }
        return fs::read(&path).map_err(|err| failed(&path, err));
    }
    Err(UniformError::MissingFile(name))
}

fn charset(ini: &[u8], data: &[u8]) -> Result<Charset, UniformError> {
    if encoding::is_utf8(ini) || encoding::is_utf8(data) {
        return Ok(Charset::Utf8);
    }
    if !ini.starts_with(b"A000") {
        return Err(UniformError::NotUniform("INI.TXT אינו פותח ברשומה A000"));
    }
    // Single byte sets, so the field is at its character position.
    match ini.get(394) {
        Some(b'1') => Ok(Charset::Iso8859_8),
        Some(b'2') => Ok(Charset::Cp862),
        _ => Err(UniformError::NotUniform("קוד ערכת התווים אינו 1 או 2")),
    }
}

/// One line of a file. Positions are 1 based and counted in characters.
struct Record {
    file: &'static str,
    line: usize,
    chars: Vec<char>,
}

fn records(file: &'static str, text: &str) -> Vec<Record> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.split('\n')
        .enumerate()
        .map(|(index, line)| Record {
            file,
            line: index + 1,
            chars: line.strip_suffix('\r').unwrap_or(line).chars().collect(),
        })
        .collect()
}

impl Record {
    fn corrupt(&self, reason: impl Into<String>) -> UniformError {
        UniformError::Corrupt {
            file: self.file,
            line: self.line,
            reason: reason.into(),
        }
    }

    fn code(&self) -> String {
        self.chars.iter().take(4).collect()
    }

    fn expect_length(&self, length: usize) -> Result<(), UniformError> {
        if self.chars.len() != length {
            return Err(self.corrupt(format!(
                "אורך הרשומה {} תווים במקום {length}. ייתכן שהקובץ קטוע",
                self.chars.len()
            )));
        }
        Ok(())
    }

    fn text(&self, start: usize, length: usize) -> String {
        let field: String = self.chars.iter().skip(start - 1).take(length).collect();
        field.trim().to_owned()
    }

    /// An unsigned numeric field. Blank is zero.
    fn number(&self, start: usize, length: usize) -> Result<u64, UniformError> {
        let field = self.text(start, length);
        if field.is_empty() {
            return Ok(0);
        }
        if !field.bytes().all(|b| b.is_ascii_digit()) {
            return Err(self.corrupt(format!("שדה מספרי לא תקין בעמדה {start}")));
        }
        field
            .parse()
            .map_err(|_| self.corrupt(format!("מספר גדול מדי בעמדה {start}")))
    }

    fn small(&self, start: usize, length: usize) -> Result<u32, UniformError> {
        u32::try_from(self.number(start, length)?)
            .map_err(|_| self.corrupt(format!("מספר גדול מדי בעמדה {start}")))
    }

    /// A signed amount with two implied decimals, as agorot.
    fn amount(&self, start: usize) -> Result<i64, UniformError> {
        let field = self.text(start, 15);
        if field.is_empty() {
            return Ok(0);
        }
        let (sign, digits) = match field.strip_prefix('-') {
            Some(digits) => (-1, digits),
            None => (1, field.strip_prefix('+').unwrap_or(&field)),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(self.corrupt(format!("סכום לא תקין בעמדה {start}")));
        }
        digits
            .parse::<i64>()
            .map(|value| sign * value)
            .map_err(|_| self.corrupt(format!("סכום לא תקין בעמדה {start}")))
    }

    /// A quantity with four implied decimals.
    fn quantity(&self, start: usize) -> Result<i64, UniformError> {
        let field = self.text(start, 17);
        field
            .strip_prefix('+')
            .unwrap_or(&field)
            .parse()
            .map_err(|_| self.corrupt(format!("כמות לא תקינה בעמדה {start}")))
    }

    fn optional_date(&self, start: usize) -> Result<Option<NaiveDate>, UniformError> {
        let value = self.small(start, 8)?;
        if value == 0 {
            return Ok(None);
        }
        let (year, month, day) = (value / 10_000, value / 100 % 100, value % 100);
        i32::try_from(year)
            .ok()
            .and_then(|year| NaiveDate::from_ymd_opt(year, month, day))
            .map(Some)
            .ok_or_else(|| self.corrupt(format!("תאריך לא תקין בעמדה {start}")))
    }

    fn date(&self, start: usize) -> Result<NaiveDate, UniformError> {
        self.optional_date(start)?
            .ok_or_else(|| self.corrupt(format!("חסר תאריך בעמדה {start}")))
    }
}

struct Header {
    total_records: u64,
    vat_number: String,
    primary_id: String,
    business_name: String,
    year: i32,
}

impl Header {
    fn read(ini: &[Record]) -> Result<Self, UniformError> {
        let record = ini
            .first()
            .filter(|record| record.code() == "A000")
            .ok_or(UniformError::NotUniform("INI.TXT אינו פותח ברשומה A000"))?;
        record.expect_length(HEADER_LENGTH)?;
        if record.text(49, 8) != SYSTEM_CONSTANT {
            return Err(UniformError::NotUniform("גרסת המבנה אינה 1.31"));
        }
        let year = match record.small(363, 4)? {
            0 => record.date(367)?.year(),
            year => i32::try_from(year).map_err(|_| record.corrupt("שנת מס לא תקינה"))?,
        };
        Ok(Self {
            total_records: record.number(10, 15)?,
            vat_number: record.text(25, 9),
            primary_id: record.text(34, 15),
            business_name: record.text(215, 50),
            year,
        })
    }
}

/// A `C100` header with the lines that belong to it.
struct SourceDocument<'a> {
    header: &'a Record,
    lines: Vec<&'a Record>,
    payments: Vec<&'a Record>,
}

/// An account of a `B110` record.
struct SourceAccount<'a> {
    record: &'a Record,
    code: u32,
    opening: i64,
    debit: i64,
    credit: i64,
}

struct Reader<'a> {
    header: &'a Header,
    batch: ImportBatch,
    issues: Vec<Issue>,
    grouped: BTreeMap<String, Vec<&'a Record>>,
    accounts: BTreeMap<String, SourceAccount<'a>>,
    items: BTreeMap<String, u32>,
    /// Document type and number to the reference and number of the entry that recorded it.
    recorded: BTreeMap<(u32, String), (String, u32)>,
    /// Account keys that documents name as their customer.
    customers: BTreeSet<String>,
}

impl<'a> Reader<'a> {
    fn new(header: &'a Header, fingerprint: String) -> Self {
        Self {
            header,
            batch: ImportBatch {
                source: Source {
                    system: format!("uniform-{}", header.vat_number),
                    fingerprint,
                },
                ..ImportBatch::default()
            },
            issues: Vec::new(),
            grouped: BTreeMap::new(),
            accounts: BTreeMap::new(),
            items: BTreeMap::new(),
            recorded: BTreeMap::new(),
            customers: BTreeSet::new(),
        }
    }

    fn block(&mut self, section: Section, key: &str, message: impl Into<String>) {
        self.issue(section, key, Severity::Blocking, message);
    }

    fn warn(&mut self, section: Section, key: &str, message: impl Into<String>) {
        self.issue(section, key, Severity::Warning, message);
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

    fn of_type(&self, code: &str) -> Vec<&'a Record> {
        self.grouped.get(code).cloned().unwrap_or_default()
    }

    /// Checks the frame of BKMVDATA and sorts its records by type.
    fn collect(&mut self, data: &'a [Record]) -> Result<(), UniformError> {
        let (first, rest) = data
            .split_first()
            .filter(|(first, _)| first.code() == "A100")
            .ok_or(UniformError::NotUniform(
                "BKMVDATA.TXT אינו פותח ברשומה A100",
            ))?;
        let (last, body) = rest
            .split_last()
            .filter(|(last, _)| last.code() == "Z900")
            .ok_or(UniformError::NotUniform(
                "BKMVDATA.TXT אינו מסתיים ברשומה Z900. ייתכן שהקובץ קטוע",
            ))?;
        first.expect_length(OPENING_RECORD_LENGTH)?;
        last.expect_length(CLOSING_RECORD_LENGTH)?;
        for record in [first, last] {
            if record.text(38, 8) != SYSTEM_CONSTANT {
                return Err(record.corrupt("חסר קבוע המערכת של מבנה 1.31"));
            }
            if record.text(23, 15) != self.header.primary_id {
                self.block(
                    Section::Source,
                    &record.code(),
                    "המזהה הראשי אינו תואם את קובץ ה-INI",
                );
            }
        }
        for record in body {
            let code = record.code();
            let Some(&(_, length)) = DATA_RECORDS.iter().find(|(known, _)| *known == code) else {
                let key = format!("{code}:{}", record.line);
                self.block(Section::Source, &key, "סוג רשומה לא מוכר");
                continue;
            };
            record.expect_length(length)?;
            if record.text(14, 9) != self.header.vat_number {
                let key = format!("{code}:{}", record.line);
                self.block(Section::Source, &key, "הרשומה שייכת לעוסק אחר");
            }
            self.grouped.entry(code).or_default().push(record);
        }
        Ok(())
    }

    fn check_counts(&mut self, ini: &[Record], data: &[Record]) -> Result<(), UniformError> {
        let found = data.len() as u64;
        let closing = match data.last() {
            Some(record) => record.number(46, 15)?,
            None => 0,
        };
        for (key, declared) in [("A000", self.header.total_records), ("Z900", closing)] {
            if declared != found {
                let message = format!("הוצהרו {declared} רשומות ונמצאו {found}");
                self.block(Section::Source, key, message);
            }
        }
        for record in data {
            if record.number(5, 9)? != record.line as u64 {
                let message = "מספור הרשומות אינו רציף: חסרה או נוספה רשומה";
                self.block(Section::Source, &record.line.to_string(), message);
                break;
            }
        }
        let mut declared = BTreeMap::new();
        for record in ini.iter().skip(1) {
            record.expect_length(SUMMARY_LENGTH)?;
            let code = record.code();
            if !DATA_RECORDS.iter().any(|(known, _)| *known == code) {
                self.block(Section::Source, &code, "סוג רשומה לא מוכר בסיכומי ה-INI");
            } else if declared
                .insert(code.clone(), record.number(5, 15)?)
                .is_some()
            {
                self.block(Section::Source, &code, "סוג הרשומה מסוכם פעמיים");
            }
        }
        for (code, _) in DATA_RECORDS {
            let found = self.of_type(code).len() as u64;
            let declared = declared.get(code).copied().unwrap_or(0);
            if declared != found {
                let message = format!("בסיכום {declared} רשומות {code} ונמצאו {found}");
                self.block(Section::Source, code, message);
            }
        }
        Ok(())
    }

    fn accounts(&mut self) -> Result<(), UniformError> {
        let mut balance = 0_i128;
        for record in self.of_type("B110") {
            let key = record.text(23, 15);
            let code = key.parse::<u32>().ok().filter(|&code| code > 0);
            let account = SourceAccount {
                record,
                code: code.unwrap_or(0),
                opening: record.amount(278)?,
                debit: record.amount(293)?,
                credit: record.amount(308)?,
            };
            balance += i128::from(account.opening);
            if code.is_none() {
                let message = "מפתח החשבון אינו מספר, ואי אפשר ליצור ממנו קוד חשבון";
                self.block(Section::Account, &key, message);
            }
            let net = i128::from(account.opening) + i128::from(account.debit)
                - i128::from(account.credit);
            let kind = if net < 0 {
                AccountType::Liability
            } else {
                AccountType::Asset
            };
            self.batch.accounts.push(Row {
                key: key.clone(),
                value: Account {
                    code: account.code,
                    name: record.text(38, 50),
                    side: kind.normal_side(),
                    kind,
                    sort_code: None,
                    vat_code: None,
                    report_section: record.text(103, 30),
                },
            });
            let message = format!(
                "סוג החשבון אינו מופיע בקובץ ונקבע לפי היתרה: {}. יש לבדוק",
                kind.label()
            );
            self.warn(Section::Account, &key, message);
            if account.opening != 0 && account.code != 0 {
                let year = self.header.year;
                self.batch.openings.push(Row {
                    key: format!("{year}:{key}"),
                    value: ImportOpening {
                        year,
                        account: account.code,
                        side: side_of(account.opening),
                        amount: account.opening.abs(),
                    },
                });
            }
            if self.accounts.insert(key.clone(), account).is_some() {
                self.block(Section::Account, &key, "החשבון מופיע פעמיים");
            }
        }
        if balance != 0 {
            let difference = i64::try_from(balance).map_or_else(|_| "?".into(), format_agorot);
            let message = format!("יתרות הפתיחה אינן מאוזנות. הפרש: {difference}");
            self.block(Section::Opening, "total", message);
        }
        Ok(())
    }

    fn items(&mut self) -> Result<(), UniformError> {
        for record in self.of_type("M100") {
            let key = record.text(63, 20);
            let number = key.parse::<u32>().ok().filter(|&number| number > 0);
            match number {
                Some(number) => {
                    self.items.insert(key.clone(), number);
                }
                None => {
                    let message = "הקוד הפנימי של הפריט אינו מספר";
                    self.block(Section::Item, &key, message);
                }
            }
            self.batch.items.push(Row {
                key,
                value: Item {
                    number: number.unwrap_or(0),
                    name: record.text(83, 50),
                    part_number: record.text(43, 20),
                    unit: record.text(173, 20),
                    cost: 0,
                    price: 0,
                    vat_code: None,
                    group: None,
                    active: true,
                },
            });
        }
        Ok(())
    }

    fn entries(&mut self) -> Result<(), UniformError> {
        let mut transactions = BTreeMap::<u64, Vec<&Record>>::new();
        for record in self.of_type("B100") {
            transactions
                .entry(record.number(23, 10)?)
                .or_default()
                .push(record);
        }
        let mut totals = BTreeMap::<String, (i128, i128)>::new();
        for (transaction, records) in transactions {
            let key = format!("{}:{transaction}", self.header.year);
            let Some(&first) = records.first() else {
                continue;
            };
            let date = first.date(157)?;
            let number = u32::try_from(transaction).unwrap_or(0);
            if number == 0 {
                self.block(Section::Entry, &key, "מספר התנועה אינו תקין");
            }
            let reference = match first.text(61, 20) {
                reference if reference.is_empty() => transaction.to_string(),
                reference => reference,
            };
            let mut lines = Vec::new();
            for record in records {
                if record.date(157)? != date {
                    self.block(Section::Entry, &key, "שורות התנועה בתאריכים שונים");
                }
                let account = record.text(173, 15);
                let mut amount = record.amount(207)?;
                let mut side = match record.number(203, 1)? {
                    1 => Side::Debit,
                    2 => Side::Credit,
                    _ => return Err(record.corrupt("סימן חובה/זכות אינו 1 או 2")),
                };
                let total = totals.entry(account.clone()).or_default();
                match side {
                    Side::Debit => total.0 += i128::from(amount),
                    Side::Credit => total.1 += i128::from(amount),
                }
                // A reversal written as a negative amount is the same line on the other side.
                if amount < 0 {
                    amount = -amount;
                    side = match side {
                        Side::Debit => Side::Credit,
                        Side::Credit => Side::Debit,
                    };
                }
                let code = self.accounts.get(&account).map_or(0, |found| found.code);
                if code == 0 {
                    let message = format!("התנועה מפנה לחשבון שאינו תקין בקובץ: {account}");
                    self.block(Section::Entry, &key, message);
                }
                lines.push(JournalLine {
                    account: code,
                    side,
                    amount,
                    project: None,
                    value_date: None,
                    second_reference: None,
                    sort_code: None,
                });
                let document_type = record.small(81, 3)?;
                if document_type != 0 {
                    self.recorded.insert(
                        (document_type, record.text(61, 20)),
                        (reference.clone(), number),
                    );
                }
            }
            self.batch.entries.push(Row {
                key,
                value: JournalEntry {
                    date,
                    reference,
                    number,
                    description: first.text(107, 50),
                    status: EntryStatus::Open,
                    lines,
                },
            });
        }
        self.check_totals(&totals);
        Ok(())
    }

    fn check_totals(&mut self, totals: &BTreeMap<String, (i128, i128)>) {
        let wrong: Vec<String> = self
            .accounts
            .iter()
            .filter(|(key, account)| {
                let found = totals.get(*key).copied().unwrap_or_default();
                found != (i128::from(account.debit), i128::from(account.credit))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in wrong {
            let message = "סך החובה או הזכות בתנועות אינו תואם את סיכום החשבון";
            self.block(Section::Account, &key, message);
        }
    }

    fn documents(&mut self) -> Result<(), UniformError> {
        let mut documents = BTreeMap::<(u32, String), SourceDocument>::new();
        for header in self.of_type("C100") {
            let id = (header.small(23, 3)?, header.text(26, 20));
            let document = SourceDocument {
                header,
                lines: Vec::new(),
                payments: Vec::new(),
            };
            if documents.insert(id.clone(), document).is_some() {
                let key = format!("{}:{}", id.0, id.1);
                self.block(Section::Document, &key, "המסמך מופיע פעמיים");
            }
        }
        for code in ["D110", "D120"] {
            for record in self.of_type(code) {
                let id = (record.small(23, 3)?, record.text(26, 20));
                match documents.get_mut(&id) {
                    Some(document) if code == "D110" => document.lines.push(record),
                    Some(document) => document.payments.push(record),
                    None => {
                        let key = format!("{}:{}", id.0, id.1);
                        let message = format!("רשומה {code} ללא כותרת מסמך");
                        self.block(Section::Document, &key, message);
                    }
                }
            }
        }
        for ((kind, number), document) in documents {
            self.document(kind, &number, &document)?;
        }
        Ok(())
    }

    fn document(
        &mut self,
        type_code: u32,
        number_text: &str,
        source: &SourceDocument,
    ) -> Result<(), UniformError> {
        let header = source.header;
        let key = format!("{type_code}:{number_text}");
        let section = if type_code == RECEIPT_TYPE {
            Section::Receipt
        } else {
            Section::Document
        };
        if header.text(400, 1) == "1" {
            self.warn(section, &key, "המסמך מבוטל במקור ולכן לא יובא");
            return Ok(());
        }
        let number = number_text.parse::<u32>().unwrap_or(0);
        if number == 0 {
            self.block(section, &key, "מספר המסמך אינו מספר חיובי");
        }
        let customer = header.text(375, 15);
        if self.accounts.contains_key(&customer) {
            self.customers.insert(customer.clone());
        } else {
            let message = "המסמך אינו מפנה לחשבון לקוח שקיים בקובץ";
            self.block(section, &key, message);
        }
        let date = match header.optional_date(401)? {
            Some(date) => date,
            None => header.date(46)?,
        };
        let total = header.amount(348)?;
        if header
            .text(363, 12)
            .bytes()
            .any(|b| matches!(b, b'1'..=b'9'))
        {
            self.block(section, &key, "ניכוי מס במקור במסמך אינו נתמך בייבוא");
        }
        if type_code == RECEIPT_TYPE {
            return self.receipt(key, number, date, customer, total, source);
        }
        let kind = match type_code {
            100 => DocumentKind::Order,
            200 => DocumentKind::DeliveryNote,
            210 => DocumentKind::Return,
            300 => DocumentKind::Proforma,
            305 => DocumentKind::TaxInvoice,
            320 => DocumentKind::InvoiceReceipt,
            _ => {
                let message = format!("סוג מסמך {type_code} אינו נתמך");
                self.block(section, &key, message);
                return Ok(());
            }
        };
        let (net, vat) = (header.amount(318)?, header.amount(333)?);
        if header.amount(303)? != 0 {
            self.block(section, &key, "הנחה כללית במסמך אינה נתמכת בייבוא");
        }
        if net.checked_add(vat) != Some(total) {
            self.block(section, &key, "סכום לפני מע\"מ ועוד מע\"מ אינו הסכום הכולל");
        }
        let (lines, rate) = self.lines(&key, source)?;
        let sum = lines.iter().try_fold(0_i64, |sum, line| {
            line.total().ok().and_then(|total| sum.checked_add(total))
        });
        if sum != Some(net) {
            self.block(section, &key, "סכום השורות אינו תואם את כותרת המסמך");
        }
        if !source.payments.is_empty() {
            let mut paid = 0_i128;
            for record in &source.payments {
                paid += i128::from(record.amount(104)?);
            }
            if paid != i128::from(total) {
                self.block(section, &key, "סכום התקבולים אינו תואם את המסמך");
            }
            self.warn(section, &key, "פרטי התקבול של המסמך אינם נשמרים בייבוא");
        }
        let entry = self.recorded.get(&(type_code, number_text.to_owned()));
        let history = entry
            .filter(|_| kind.posts_to_journal())
            .map(|(reference, entry_number)| History {
                reference: reference.clone(),
                number: *entry_number,
                vat_rate: rate,
                vat,
            });
        if history.is_none() && kind.posts_to_journal() && !self.batch.entries.is_empty() {
            let message = "לא נמצאה פקודת היומן של המסמך, ורישום חדש היה כופל את הסכום";
            self.block(section, &key, message);
        }
        self.batch.documents.push(Row {
            key,
            value: ImportDocument {
                kind,
                number,
                date,
                due: header.optional_date(262)?,
                customer,
                notes: String::new(),
                lines,
                total,
                history,
            },
        });
        Ok(())
    }

    /// The lines of a document and the VAT rate they share, in basis points.
    fn lines(
        &mut self,
        key: &str,
        source: &SourceDocument,
    ) -> Result<(Vec<DocumentLine>, u32), UniformError> {
        let mut records = Vec::new();
        for &record in &source.lines {
            records.push((record.small(46, 4)?, record));
        }
        records.sort_by_key(|&(position, _)| position);
        let mut lines = Vec::new();
        let mut rates = BTreeSet::new();
        for (_, record) in records {
            let quantity = record.quantity(224)?;
            if quantity % 10 != 0 {
                let message = "כמות עם יותר משלוש ספרות אחרי הנקודה";
                self.block(Section::Document, key, message);
            }
            if record.amount(256)? != 0 {
                self.block(Section::Document, key, "הנחת שורה אינה נתמכת בייבוא");
            }
            rates.insert(record.small(286, 4)?);
            let catalog = record.text(74, 20);
            let line = DocumentLine {
                item: self.items.get(&catalog).copied(),
                description: record.text(94, 30),
                quantity: quantity / 10,
                unit_price: record.amount(241)?,
                sort_code: None,
                project: None,
            };
            if line.total().ok() != Some(record.amount(271)?) {
                let message = "כמות כפול מחיר אינה סכום השורה";
                self.block(Section::Document, key, message);
            }
            lines.push(line);
        }
        if rates.len() > 1 {
            let message = "במסמך יותר משיעור מע\"מ אחד";
            self.block(Section::Document, key, message);
        }
        Ok((lines, rates.first().copied().unwrap_or(0)))
    }

    fn receipt(
        &mut self,
        key: String,
        number: u32,
        date: NaiveDate,
        customer: String,
        total: i64,
        source: &SourceDocument,
    ) -> Result<(), UniformError> {
        if source.header.amount(333)? != 0 {
            self.block(Section::Receipt, &key, "בקבלה רשום מע\"מ");
        }
        if !source.lines.is_empty() {
            self.block(Section::Receipt, &key, "בקבלה יש שורות מסמך");
        }
        let mut records = Vec::new();
        for &record in &source.payments {
            records.push((record.small(46, 4)?, record));
        }
        records.sort_by_key(|&(position, _)| position);
        let mut payments = Vec::new();
        for (_, record) in records {
            let method = match record.number(50, 1)? {
                1 => PaymentMethod::Cash,
                2 => PaymentMethod::Cheque(Cheque {
                    bank: record.small(51, 10)?,
                    branch: record.small(61, 10)?,
                    number: record.number(86, 10)?,
                    due: record.date(96)?,
                }),
                3 => PaymentMethod::CreditCard,
                4 => PaymentMethod::BankTransfer,
                other => {
                    let message = format!("אמצעי תשלום {other} אינו נתמך");
                    self.block(Section::Receipt, &key, message);
                    continue;
                }
            };
            payments.push(Payment {
                method,
                amount: record.amount(104)?,
            });
        }
        let paid: i128 = payments.iter().map(|p| i128::from(p.amount)).sum();
        if paid != i128::from(total) {
            self.block(Section::Receipt, &key, "סכום התקבולים אינו תואם את הקבלה");
        }
        if !self.batch.entries.is_empty() {
            let message = "ייבוא הקבלה רושם פקודה חדשה. יש לוודא שאינה כופלת פקודה שיובאה";
            self.warn(Section::Receipt, &key, message);
        }
        self.batch.receipts.push(Row {
            key,
            value: ImportReceipt {
                number,
                date,
                customer,
                notes: String::new(),
                payments,
            },
        });
        Ok(())
    }

    /// Cards for the accounts that documents name or that carry a tax number.
    fn cards(&mut self) -> Result<(), UniformError> {
        let mut cards = Vec::new();
        for (key, account) in &self.accounts {
            let record = account.record;
            let tax_number = record.number(327, 9)?;
            let named = self.customers.contains(key);
            if !named && tax_number == 0 {
                continue;
            }
            let net = i128::from(account.opening) + i128::from(account.debit)
                - i128::from(account.credit);
            let kind = if named || net >= 0 {
                CardKind::Customer
            } else {
                CardKind::Supplier
            };
            let tax_id = (tax_number != 0)
                .then(|| TaxId::from_source(&format!("{tax_number:09}")))
                .transpose()
                .map_err(|err| record.corrupt(err.to_string()))?;
            let address = format!("{} {}", record.text(133, 50), record.text(183, 10));
            cards.push((
                key.clone(),
                account.code,
                Customer {
                    name: record.text(38, 50),
                    kind,
                    tax_id,
                    address: address.trim().to_owned(),
                    city: record.text(193, 30),
                    contact: String::new(),
                    phone: String::new(),
                    email: String::new(),
                    payment_days: 0,
                    withholding: WithholdingRate::default(),
                    active: true,
                    vat_dealer: None,
                },
            ));
        }
        for (key, account, card) in cards {
            if !self.customers.contains(&key) {
                let message = format!("סוג הכרטיס נקבע לפי היתרה: {}. יש לבדוק", card.kind.label());
                self.warn(Section::Customer, &key, message);
            }
            self.batch.customer_accounts.push(Row {
                key: key.clone(),
                value: ImportCustomerAccount {
                    customer: key.clone(),
                    account,
                },
            });
            self.batch.customers.push(Row { key, value: card });
        }
        Ok(())
    }
}

fn side_of(amount: i64) -> Side {
    if amount < 0 {
        Side::Credit
    } else {
        Side::Debit
    }
}
