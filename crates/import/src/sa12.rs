//! Reads the business tables of a SQL Anywhere 11 or 12 database file with a 4,096 byte page,
//! without the database engine. The layout was worked out from sample files, so anything that
//! does not match what those files showed is refused rather than guessed.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};

use crate::encoding;

const PAGE: usize = 4096;
const MAX_FILE_BYTES: u64 = 1 << 30;

// File header, on page 0.
const MAGIC_AT: usize = 20;
const MAGIC: u32 = 0xDA7A_BA5E;
const PAGE_SHIFT_AT: usize = 26;
const PAGE_SHIFT: u16 = 12;
/// Pages the engine has in use. A preallocated file may be longer, never shorter.
const PAGE_COUNT_AT: usize = 28;
const FORMAT_AT: usize = 168;
const FORMAT_SA11: u32 = 0x10B;
const FORMAT_SA12: u32 = 0x121;

// Table data page.
const PAGE_TYPE_AT: usize = 16;
const TABLE_PAGE: u8 = 4;
const SLOT_COUNT_AT: usize = 22;
const PAGE_TABLE_AT: usize = 24;
const SLOTS_AT: usize = 28;
/// The engine overwrites these bytes of a page and keeps the originals in the header.
const TAIL_AT: usize = 4080;
const ROW_END_LIMIT: usize = 4092;

const ROW_PLAIN: u8 = 0;
/// A piece of a row stored elsewhere on the page. It is not a row of its own.
const ROW_FRAGMENT: u8 = 4;

// The two catalog tables, and the names they list themselves under.
const TABLES_ID: u32 = 1;
const COLUMNS_ID: u32 = 2;
const TABLES_NAME: &str = "ISYSTAB";
const COLUMNS_NAME: &str = "ISYSTABCOL";
/// Every table of the bookkeeping program carries this prefix; the rest belong to the engine.
const BUSINESS_PREFIX: &str = "t_";

#[derive(Debug, thiserror::Error)]
pub enum Sa12Error {
    #[error("לא ניתן לקרוא את הקובץ {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("הקובץ גדול מדי לקריאה")]
    TooLarge,
    #[error("הקובץ אינו מסד נתונים נתמך: {0}")]
    Unsupported(&'static str),
    #[error("הקובץ קטוע: הוא מסתיים בעמוד {found} במקום {expected}")]
    Truncated { found: usize, expected: usize },
    #[error("קטלוג הטבלאות אינו קריא. ייתכן שהקובץ מוצפן או פגום: {0}")]
    Catalog(String),
    #[error("טבלה {table}, עמוד {page}: {reason}")]
    Row {
        table: String,
        page: usize,
        reason: String,
    },
    #[error(
        "טבלה {table}, עמוד {page}: נקראו {read} שורות והקטלוג מצהיר על {declared}. \
         הקובץ לא נקלט. סגרו את התוכנה המקורית כראוי והעתיקו אותו שוב"
    )]
    RowCount {
        table: String,
        /// The last page holding rows of the table, 0 when none was found.
        page: usize,
        read: u64,
        declared: u64,
    },
}

/// An exact decimal: `units / 10^places`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    pub units: i128,
    pub places: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Integer(i64),
    Decimal(Decimal),
    Date(NaiveDateTime),
    Text(String),
    Binary(Vec<u8>),
    /// A fixed size type the import has no use for yet, as stored.
    Raw([u8; 8]),
}

#[derive(Debug)]
pub struct Table {
    columns: Vec<String>,
    rows: Vec<Vec<Option<Value>>>,
}

impl Table {
    /// Column names in storage order. They differ between versions of the program.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().map(|values| Row {
            columns: &self.columns,
            values,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    columns: &'a [String],
    values: &'a [Option<Value>],
}

impl<'a> Row<'a> {
    /// `None` both for NULL and for a column this version of the schema does not have;
    /// [`Table::columns`] tells them apart.
    pub fn get(&self, column: &str) -> Option<&'a Value> {
        let index = self.columns.iter().position(|name| name == column)?;
        self.values[index].as_ref()
    }

    /// The columns that are not NULL.
    pub fn values(&self) -> impl Iterator<Item = (&'a str, &'a Value)> {
        self.columns
            .iter()
            .zip(self.values)
            .filter_map(|(name, value)| Some((name.as_str(), value.as_ref()?)))
    }
}

#[derive(Debug)]
pub struct Book {
    tables: BTreeMap<String, Table>,
}

impl Book {
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    pub fn tables(&self) -> impl Iterator<Item = (&str, &Table)> {
        self.tables
            .iter()
            .map(|(name, table)| (name.as_str(), table))
    }
}

/// Reads the whole file into memory and never writes to it.
pub fn read(path: &Path) -> Result<Book, Sa12Error> {
    parse(&read_bytes(path)?)
}

/// The bytes of a file small enough to be a database, for [`parse`].
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, Sa12Error> {
    let failed = |source| Sa12Error::Io {
        path: path.to_owned(),
        source,
    };
    if fs::metadata(path).map_err(failed)?.len() > MAX_FILE_BYTES {
        return Err(Sa12Error::TooLarge);
    }
    fs::read(path).map_err(failed)
}

/// Whether the first bytes of a file are those of a SQL Anywhere database. Whether this reader
/// supports it is for [`parse`] to say.
pub fn has_header(start: &[u8]) -> bool {
    u32_at(start, MAGIC_AT) == Some(MAGIC)
}

pub fn parse(file: &[u8]) -> Result<Book, Sa12Error> {
    check_header(file)?;
    let stored = stored_rows(file)?;
    let catalog = Catalog::read(&stored)?;

    let mut tables = BTreeMap::new();
    for (&id, declared) in &catalog.tables {
        if !declared.name.starts_with(BUSINESS_PREFIX) {
            continue;
        }
        let table = read_table(
            &declared.name,
            catalog.columns.get(&id),
            stored.get(&id).map_or(&[][..], Vec::as_slice),
            declared.rows,
        )?;
        tables.insert(declared.name.clone(), table);
    }
    Ok(Book { tables })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// A string prefixed by its length in one byte.
fn short_bytes(bytes: &[u8], at: usize) -> Option<&[u8]> {
    let length = usize::from(*bytes.get(at)?);
    bytes.get(at + 1..at + 1 + length)
}

fn check_header(file: &[u8]) -> Result<(), Sa12Error> {
    if file.len() < PAGE || u32_at(file, MAGIC_AT) != Some(MAGIC) {
        return Err(Sa12Error::Unsupported("אין בו כותרת של SQL Anywhere"));
    }
    if u16_at(file, PAGE_SHIFT_AT) != Some(PAGE_SHIFT) {
        return Err(Sa12Error::Unsupported("גודל העמוד אינו 4096"));
    }
    if !matches!(u32_at(file, FORMAT_AT), Some(FORMAT_SA11 | FORMAT_SA12)) {
        return Err(Sa12Error::Unsupported("גרסת הקובץ אינה מוכרת"));
    }
    let expected = u32_at(file, PAGE_COUNT_AT).unwrap_or(0) as usize;
    let found = file.len() / PAGE;
    if !file.len().is_multiple_of(PAGE) || found < expected {
        return Err(Sa12Error::Truncated {
            found,
            expected: expected.max(found + 1),
        });
    }
    Ok(())
}

/// A row as it sits on its page, length prefix included.
struct Stored {
    page: usize,
    bytes: Vec<u8>,
}

/// The rows of every table, by table id. A slot pointing outside its page is kept as an
/// empty row, so it is refused only if the table is one that gets read.
fn stored_rows(file: &[u8]) -> Result<BTreeMap<u32, Vec<Stored>>, Sa12Error> {
    let mut tables: BTreeMap<u32, Vec<Stored>> = BTreeMap::new();
    for (number, page) in file.as_chunks::<PAGE>().0.iter().enumerate().skip(1) {
        // A page that does not carry its own number is a stale copy.
        if u32_at(page, 0) != u32::try_from(number).ok() || page[PAGE_TYPE_AT] != TABLE_PAGE {
            continue;
        }
        let mut page = page.to_vec();
        page.copy_within(18..20, TAIL_AT);
        page.copy_within(6..16, TAIL_AT + 2);

        let damaged = || Sa12Error::Row {
            table: "לא ידועה".to_owned(),
            page: number,
            reason: "מערך השורות של העמוד פגום".to_owned(),
        };
        let slots = u16_at(&page, SLOT_COUNT_AT).ok_or_else(damaged)?;
        let table = u32_at(&page, PAGE_TABLE_AT).ok_or_else(damaged)?;
        for slot in 0..usize::from(slots) {
            let offset = usize::from(u16_at(&page, SLOTS_AT + 2 * slot).ok_or_else(damaged)?);
            if offset == 0 {
                continue;
            }
            let start = offset + SLOTS_AT;
            let length = (start < ROW_END_LIMIT)
                .then(|| u16_at(&page, start))
                .flatten()
                .map(usize::from);
            if length == Some(0) {
                continue;
            }
            let bytes = length
                .and_then(|length| page.get(start..start + length))
                .unwrap_or_default()
                .to_vec();
            tables.entry(table).or_default().push(Stored {
                page: number,
                bytes,
            });
        }
    }
    Ok(tables)
}

struct DeclaredTable {
    name: String,
    rows: u64,
}

struct Column {
    name: String,
    domain: u16,
    nullable: bool,
}

struct Catalog {
    tables: BTreeMap<u32, DeclaredTable>,
    /// By table id, then by column id, which is the storage order.
    columns: BTreeMap<u32, BTreeMap<u32, Column>>,
}

impl Catalog {
    fn read(stored: &BTreeMap<u32, Vec<Stored>>) -> Result<Self, Sa12Error> {
        let rows_of = |id| stored.get(&id).map_or(&[][..], Vec::as_slice);

        // The pages of the table list also hold rows of other shapes, which carry no name.
        let tables: BTreeMap<u32, DeclaredTable> = rows_of(TABLES_ID)
            .iter()
            .filter_map(|row| table_entry(&row.bytes))
            .collect();

        let mut columns: BTreeMap<u32, BTreeMap<u32, Column>> = BTreeMap::new();
        let mut column_count = 0;
        for row in rows_of(COLUMNS_ID) {
            if row.bytes.get(2) == Some(&ROW_FRAGMENT) {
                continue;
            }
            let (table, id, column) = column_entry(&row.bytes).ok_or_else(|| {
                Sa12Error::Catalog(format!("שורת עמודה פגומה בעמוד {}", row.page))
            })?;
            columns.entry(table).or_default().insert(id, column);
            column_count += 1;
        }

        // The catalog counts its own rows, which shows whether the catalog itself is whole.
        for (name, read) in [(TABLES_NAME, tables.len()), (COLUMNS_NAME, column_count)] {
            let declared = tables.values().find(|table| table.name == name);
            let declared = declared
                .ok_or_else(|| Sa12Error::Catalog(format!("הטבלה {name} לא נמצאה")))?
                .rows;
            if declared != read as u64 {
                return Err(Sa12Error::Catalog(format!(
                    "בטבלה {name} נקראו {read} שורות מתוך {declared}"
                )));
            }
        }
        Ok(Self { tables, columns })
    }
}

fn table_entry(row: &[u8]) -> Option<(u32, DeclaredTable)> {
    if row.get(2) != Some(&ROW_PLAIN) {
        return None;
    }
    let name = short_bytes(row, 54)?;
    let is_identifier = !name.is_empty()
        && name
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if !is_identifier {
        return None;
    }
    let table = DeclaredTable {
        name: String::from_utf8_lossy(name).into_owned(),
        rows: u64_at(row, 10)?,
    };
    Some((u32_at(row, 4)?, table))
}

fn column_entry(row: &[u8]) -> Option<(u32, u32, Column)> {
    if row.get(2) != Some(&ROW_PLAIN) || row.get(14) != Some(&1) {
        return None;
    }
    let nullable = match row.get(15)? {
        b'Y' => true,
        b'N' => false,
        _ => return None,
    };
    let column = Column {
        name: std::str::from_utf8(short_bytes(row, 38)?).ok()?.to_owned(),
        domain: u16_at(row, 12)?,
        nullable,
    };
    Some((u32_at(row, 4)?, u32_at(row, 8)?, column))
}

fn read_table(
    name: &str,
    columns: Option<&BTreeMap<u32, Column>>,
    stored: &[Stored],
    declared: u64,
) -> Result<Table, Sa12Error> {
    let refuse = |page, reason| Sa12Error::Row {
        table: name.to_owned(),
        page,
        reason,
    };
    let columns: Vec<&Column> = columns.into_iter().flat_map(BTreeMap::values).collect();

    let mut rows = Vec::new();
    let mut last_page = 0;
    for row in stored {
        match row.bytes.get(2) {
            Some(&ROW_FRAGMENT) => continue,
            Some(&ROW_PLAIN) if !columns.is_empty() => {}
            Some(&ROW_PLAIN) => {
                return Err(refuse(row.page, "אין לטבלה עמודות בקטלוג".to_owned()));
            }
            Some(flag) => {
                return Err(refuse(row.page, format!("סוג שורה לא מוכר ({flag})")));
            }
            None => return Err(refuse(row.page, "שורה מחוץ לגבולות העמוד".to_owned())),
        }
        let values = decode_row(&columns, &row.bytes).map_err(|reason| refuse(row.page, reason))?;
        rows.push(values);
        last_page = row.page;
    }

    if rows.len() as u64 != declared {
        return Err(Sa12Error::RowCount {
            table: name.to_owned(),
            page: last_page,
            read: rows.len() as u64,
            declared,
        });
    }
    Ok(Table {
        columns: columns.iter().map(|column| column.name.clone()).collect(),
        rows,
    })
}

/// Row layout: length, flag, one presence bit per nullable column (high bit first), then the
/// present values in column order.
fn decode_row(columns: &[&Column], row: &[u8]) -> Result<Vec<Option<Value>>, String> {
    let nullable = columns.iter().filter(|column| column.nullable).count();
    let bitmap = row
        .get(3..3 + nullable.div_ceil(8))
        .ok_or("השורה קצרה ממפת ה-NULL")?;
    let mut rest = &row[3 + bitmap.len()..];
    let mut bits = (0..nullable).map(|bit| bitmap[bit / 8] & (0x80 >> (bit % 8)) != 0);

    let mut values = Vec::with_capacity(columns.len());
    for column in columns {
        let present = !column.nullable || bits.next() == Some(true);
        let value = present
            .then(|| decode_value(column.domain, &mut rest))
            .transpose()
            .map_err(|reason| format!("עמודה {}: {reason}", column.name))?;
        values.push(value);
    }
    if !rest.is_empty() {
        return Err(format!("נותרו {} בתים בסוף השורה", rest.len()));
    }
    Ok(values)
}

fn take<'a>(rest: &mut &'a [u8], length: usize) -> Result<&'a [u8], &'static str> {
    let (head, tail) = rest
        .split_at_checked(length)
        .ok_or("הערך חורג מסוף השורה")?;
    *rest = tail;
    Ok(head)
}

fn take_array<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], &'static str> {
    let (head, tail) = rest
        .split_first_chunk::<N>()
        .ok_or("הערך חורג מסוף השורה")?;
    *rest = tail;
    Ok(*head)
}

/// Lengths from this value up mark a string stored outside the row.
const LONG_STRING: u8 = 0xF0;

fn decode_value(domain: u16, rest: &mut &[u8]) -> Result<Value, String> {
    let value = match domain {
        1 => Value::Integer(i16::from_le_bytes(take_array(rest)?).into()),
        2 => Value::Integer(i32::from_le_bytes(take_array(rest)?).into()),
        21 => Value::Integer(u32::from_le_bytes(take_array(rest)?).into()),
        19 | 24 => Value::Integer(take_array::<1>(rest)?[0].into()),
        3 => Value::Decimal(decode_decimal(rest)?),
        6 => Value::Date(decode_date(u32::from_le_bytes(take_array(rest)?))?),
        7..=12 => {
            let [length] = take_array(rest)?;
            if length >= LONG_STRING {
                return Err("טקסט ארוך השמור מחוץ לשורה אינו נתמך".to_owned());
            }
            let bytes = take(rest, length.into())?;
            if domain <= 10 {
                Value::Text(decode_text(bytes))
            } else {
                Value::Binary(bytes.to_vec())
            }
        }
        5 | 13 | 14 | 20 => Value::Raw(take_array(rest)?),
        _ => return Err(format!("טיפוס נתונים לא מוכר ({domain})")),
    };
    Ok(value)
}

fn decode_text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| encoding::cp1255(byte).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Minutes since 1600-02-29.
fn decode_date(minutes: u32) -> Result<NaiveDateTime, &'static str> {
    NaiveDate::from_ymd_opt(1600, 2, 29)
        .and_then(|epoch| epoch.and_hms_opt(0, 0, 0))
        .and_then(|epoch| epoch.checked_add_signed(TimeDelta::minutes(minutes.into())))
        .ok_or("תאריך מחוץ לטווח")
}

const POSITIVE_ZERO: i32 = 0xC0;
const NEGATIVE_ZERO: i32 = 0x40;

/// Digit count, then a sign and exponent byte, then base 100 digits from the lowest up.
/// From `0x80` up the number is positive with a power of 100 of `byte - 0xC0`; below it the
/// number is negative with a power of `byte - 0x40`.
fn decode_decimal(rest: &mut &[u8]) -> Result<Decimal, String> {
    let [count, exponent] = take_array(rest)?;
    let digits = take(rest, count.into())?;
    if digits.is_empty() {
        return Ok(Decimal {
            units: 0,
            places: 0,
        });
    }

    let (sign, zero) = match exponent {
        0x80.. => (1, POSITIVE_ZERO),
        _ => (-1, NEGATIVE_ZERO),
    };
    let power = i32::from(exponent) - zero;
    let too_big = || "מספר גדול מדי".to_owned();
    let mut units: i128 = 0;
    for &digit in digits.iter().rev() {
        if digit > 99 {
            return Err("ספרה לא חוקית במספר".to_owned());
        }
        units = units
            .checked_mul(100)
            .and_then(|units| units.checked_add(digit.into()))
            .ok_or_else(too_big)?;
    }
    if power > 0 {
        units = 100_i128
            .checked_pow(power.unsigned_abs())
            .and_then(|scale| units.checked_mul(scale))
            .ok_or_else(too_big)?;
    }
    Ok(Decimal {
        units: sign * units,
        places: 2 * (-power).max(0).unsigned_abs(),
    })
}
