//! Reads xls, xlsx and delimited text into one table model.
//!
//! The reader decides only what the file itself shows: it does not pick one of several
//! sheets, and it does not invent a header row. Hebrew stored in visual order is returned in
//! logical order.

use std::fs::File;
use std::io::{self, Cursor, Read};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use auden_core::money::parse_agorot;
use calamine::{Data, Reader, Xls, XlsOptions, Xlsx};
use chrono::{Days, NaiveDate};

use crate::encoding::{self, Charset};

const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_XLS_CELLS: usize = 5_000_000;
const HEADER_SEARCH_LINES: u32 = 30;
const SAMPLE_ROWS: usize = 100;
const CFB_MAGIC: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
/// Serials of 1900-03-01 and 2100-12-31. Earlier serials are off by Excel's 1900 leap day.
const SERIALS: std::ops::RangeInclusive<f64> = 61.0..=73_415.0;

#[derive(Debug, thiserror::Error)]
pub enum TableError {
    #[error("אי אפשר לקרוא את {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("הקובץ גדול מדי")]
    TooLarge,
    #[error("הקובץ ריק")]
    Empty,
    #[error("הקובץ פגום או מוגן בסיסמה, ואי אפשר לקרוא אותו")]
    Damaged,
    #[error("זה אינו קובץ Excel או קובץ טקסט מופרד")]
    Unsupported,
    #[error("קידוד הקובץ אינו מוכר. יש לשמור אותו כ-UTF-8 ולנסות שוב")]
    UnknownEncoding,
    #[error("לא זוהה מפריד עמודות (פסיק, נקודה-פסיק או טאב)")]
    NoDelimiter,
    #[error("בקובץ יש כמה גיליונות עם נתונים ({0}). יש להשאיר רק את הגיליון לייבוא")]
    SeveralSheets(String),
    #[error("לא נמצאה שורת כותרות ב-30 השורות הראשונות")]
    NoHeader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    /// Also reported for ISO-8859-8 files that hold nothing but letters and ASCII, since
    /// the two sets agree on every such byte.
    Windows1255,
    Cp862,
    Iso8859_8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Xls,
    Xlsx,
    Delimited {
        delimiter: char,
        encoding: TextEncoding,
    },
}

/// How the file stored its Hebrew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HebrewOrder {
    Logical,
    Visual,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Date(NaiveDate),
    Bool(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    DayFirst,
    MonthFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateBasis {
    /// Some value in the column is only a date one way round.
    Proven,
    /// Every value reads both ways, so the Israeli day-first order was taken.
    Assumed,
    /// Values contradict each other. No text date of the column is decoded.
    Conflicting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateColumn {
    pub column: usize,
    /// `None` when the basis is `Conflicting`.
    pub order: Option<DateOrder>,
    pub basis: DateBasis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Line or sheet row, counted from 1.
    pub number: u32,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// Empty for delimited text.
    pub name: String,
    /// The line of the header, `None` when there is none. `rows` then holds every line.
    pub header: Option<u32>,
    /// Header names, empty without a header.
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
    /// Lines of totals that were left out of `rows`.
    pub summary_lines: Vec<u32>,
    /// One entry per column that holds text dates written as day and month numbers.
    pub date_columns: Vec<DateColumn>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workbook {
    pub format: Format,
    pub hebrew: HebrewOrder,
    pub sheets: Vec<Sheet>,
}

impl Workbook {
    /// The one sheet that can be imported as is.
    pub fn table(&self) -> Result<&Sheet, TableError> {
        let used: Vec<&Sheet> = self
            .sheets
            .iter()
            .filter(|sheet| sheet.header.is_some() || !sheet.rows.is_empty())
            .collect();
        match used.as_slice() {
            [] => Err(TableError::Empty),
            [sheet] if sheet.header.is_some() => Ok(sheet),
            [_] => Err(TableError::NoHeader),
            several => {
                let names: Vec<&str> = several.iter().map(|sheet| sheet.name.as_str()).collect();
                Err(TableError::SeveralSheets(names.join(", ")))
            }
        }
    }
}

impl Cell {
    pub fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(text) => text.clone(),
            Cell::Number(number) => number.to_string(),
            Cell::Date(date) => date.format("%Y-%m-%d").to_string(),
            Cell::Bool(value) => value.to_string(),
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Cell::Number(number) => Some(*number),
            Cell::Text(text) => plain_number(text)?.parse().ok(),
            _ => None,
        }
    }

    /// The value as money. `None` when it is not a number or is finer than an agora.
    pub fn agorot(&self) -> Option<i64> {
        let text = match self {
            Cell::Number(number) => {
                let scaled = number * 100.0;
                let whole = (scaled - scaled.round()).abs() < 1e-6;
                if !whole || scaled.abs() > 9e15 {
                    return None;
                }
                return Some(scaled.round() as i64);
            }
            Cell::Text(text) => plain_number(text)?,
            _ => return None,
        };
        match text.strip_prefix('-') {
            Some(unsigned) => parse_agorot(unsigned).ok().map(|value| -value),
            None => parse_agorot(&text).ok(),
        }
    }

    /// A real date, an Excel serial, or a text date read in the order of its column.
    pub fn date(&self, order: Option<DateOrder>) -> Option<NaiveDate> {
        match self {
            Cell::Date(date) => Some(*date),
            Cell::Number(serial) => from_serial(*serial),
            Cell::Text(text) => match TextDate::parse(text)? {
                TextDate::Fixed(date) => Some(date),
                TextDate::Numbers(first, second, year) => {
                    let (day, month) = match order? {
                        DateOrder::DayFirst => (first, second),
                        DateOrder::MonthFirst => (second, first),
                    };
                    NaiveDate::from_ymd_opt(year, month, day)
                }
                TextDate::Serial(serial) => from_serial(serial),
            },
            _ => None,
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, Cell::Empty)
    }

    /// Text that can name a column.
    fn is_label(&self) -> bool {
        matches!(self, Cell::Text(text)
            if plain_number(text).is_none() && TextDate::parse(text).is_none())
    }
}

impl Sheet {
    /// The date in a cell, `row` and `column` counted from 0 within `rows`.
    pub fn date(&self, row: usize, column: usize) -> Option<NaiveDate> {
        let order = match self.date_columns.iter().find(|d| d.column == column) {
            Some(decision) => decision.order,
            None => Some(DateOrder::DayFirst),
        };
        self.rows.get(row)?.cells.get(column)?.date(order)
    }
}

/// `-1250.50` out of `(1,250.50)`, `₪ 1,250.50-` and the like.
fn plain_number(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '₪'))
        .collect();
    let text = text.replace("ש\"ח", "");
    let mut body = text.trim();
    let mut negative = false;
    if let Some(inner) = body.strip_prefix('(').and_then(|b| b.strip_suffix(')')) {
        body = inner.trim();
        negative = true;
    } else if let Some(rest) = body.strip_prefix('-').or_else(|| body.strip_suffix('-')) {
        body = rest.trim();
        negative = true;
    }
    let (whole, fraction) = match body.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (body, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut groups = whole.split(',');
    let first = groups.next()?;
    let rest: Vec<&str> = groups.collect();
    let grouped = rest.is_empty() || first.len() <= 3;
    if !digits(first) || !grouped || !rest.iter().all(|g| g.len() == 3 && digits(g)) {
        return None;
    }
    if fraction.is_some_and(|f| !digits(f)) {
        return None;
    }
    let sign = if negative { "-" } else { "" };
    let point = fraction.map(|f| format!(".{f}")).unwrap_or_default();
    Some(format!("{sign}{first}{}{point}", rest.concat()))
}

fn from_serial(serial: f64) -> Option<NaiveDate> {
    if !SERIALS.contains(&serial) {
        return None;
    }
    NaiveDate::from_ymd_opt(1899, 12, 30)?.checked_add_days(Days::new(serial as u64))
}

enum TextDate {
    /// Year first, so there is nothing to decide.
    Fixed(NaiveDate),
    /// Two numbers in the order written, then the year.
    Numbers(u32, u32, i32),
    Serial(f64),
}

impl TextDate {
    fn parse(text: &str) -> Option<Self> {
        let token = text.split([' ', 'T']).find(|part| !part.is_empty())?;
        if token.len() == 5 && token.bytes().all(|b| b.is_ascii_digit()) {
            let serial: f64 = token.parse().ok()?;
            return SERIALS.contains(&serial).then_some(Self::Serial(serial));
        }
        let separator = token.chars().find(|c| matches!(c, '/' | '.' | '-'))?;
        let parts: Vec<&str> = token.split(separator).collect();
        let [first, second, third] = parts.as_slice() else {
            return None;
        };
        let number = |part: &str| -> Option<u32> {
            let valid = (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
            valid.then(|| part.parse().ok()).flatten()
        };
        let (a, b, c) = (number(first)?, number(second)?, number(third)?);
        if first.len() == 4 {
            return NaiveDate::from_ymd_opt(a as i32, b, c).map(Self::Fixed);
        }
        let year = match third.len() {
            4 => c as i32,
            2 if c < 70 => 2000 + c as i32,
            2 => 1900 + c as i32,
            _ => return None,
        };
        let day_month = |day: u32, month: u32| (1..=31).contains(&day) && (1..=12).contains(&month);
        (day_month(a, b) || day_month(b, a)).then_some(Self::Numbers(a, b, year))
    }
}

fn date_columns(rows: &[Row]) -> Vec<DateColumn> {
    let width = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    let mut columns = Vec::new();
    for column in 0..width {
        let (mut found, mut day_first, mut month_first) = (false, false, false);
        for row in rows {
            let Some(Cell::Text(text)) = row.cells.get(column) else {
                continue;
            };
            if let Some(TextDate::Numbers(first, second, _)) = TextDate::parse(text) {
                found = true;
                day_first |= first > 12;
                month_first |= second > 12;
            }
        }
        if !found {
            continue;
        }
        let (order, basis) = match (day_first, month_first) {
            (true, true) => (None, DateBasis::Conflicting),
            (true, false) => (Some(DateOrder::DayFirst), DateBasis::Proven),
            (false, true) => (Some(DateOrder::MonthFirst), DateBasis::Proven),
            (false, false) => (Some(DateOrder::DayFirst), DateBasis::Assumed),
        };
        columns.push(DateColumn {
            column,
            order,
            basis,
        });
    }
    columns
}

/// A sheet before anything was decided about it.
struct Grid {
    name: String,
    rows: Vec<Row>,
}

pub fn read(path: &Path) -> Result<Workbook, TableError> {
    let failed = |source| TableError::Io {
        path: path.to_owned(),
        source,
    };
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(failed)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(TableError::TooLarge);
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if bytes.is_empty() {
        return Err(TableError::Empty);
    }

    let (format, mut grids) = if bytes.starts_with(CFB_MAGIC) {
        (Format::Xls, guarded(|| read_xls(&bytes))?)
    } else if bytes.starts_with(ZIP_MAGIC) {
        (Format::Xlsx, guarded(|| read_xlsx(&bytes))?)
    } else if extension == "xlsx" {
        return Err(TableError::Damaged);
    } else {
        // Some programs name their text exports `.xls`, so only the content counts here.
        let (format, grid) = read_delimited(&bytes)?;
        (format, vec![grid])
    };

    let hebrew = hebrew_order(&grids);
    if hebrew == HebrewOrder::Visual {
        let cells = grids
            .iter_mut()
            .flat_map(|g| &mut g.rows)
            .flat_map(|r| &mut r.cells);
        for cell in cells {
            if let Cell::Text(text) = cell {
                *text = logical(text);
            }
        }
    }
    Ok(Workbook {
        format,
        hebrew,
        sheets: grids.into_iter().map(sheet).collect(),
    })
}

/// The spreadsheet parser must not take the program down on a file it did not expect.
fn guarded(parse: impl FnOnce() -> Result<Vec<Grid>, TableError>) -> Result<Vec<Grid>, TableError> {
    panic::catch_unwind(AssertUnwindSafe(parse)).unwrap_or(Err(TableError::Damaged))
}

fn read_xls(bytes: &[u8]) -> Result<Vec<Grid>, TableError> {
    let mut options = XlsOptions::default();
    options.max_cells = MAX_XLS_CELLS;
    let book = Xls::new_with_options(Cursor::new(bytes), options);
    grids(book.map_err(|_| TableError::Damaged)?)
}

fn read_xlsx(bytes: &[u8]) -> Result<Vec<Grid>, TableError> {
    let book = Xlsx::new(Cursor::new(bytes));
    grids(book.map_err(|_| TableError::Damaged)?)
}

fn grids<'a>(mut book: impl Reader<Cursor<&'a [u8]>>) -> Result<Vec<Grid>, TableError> {
    let mut grids = Vec::new();
    for name in book.sheet_names() {
        let range = book
            .worksheet_range(&name)
            .map_err(|_| TableError::Damaged)?;
        let first_row = range.start().map_or(0, |(row, _)| row);
        let rows = range
            .rows()
            .zip(first_row + 1..)
            .map(|(cells, number)| Row {
                number,
                cells: cells.iter().map(cell).collect(),
            })
            .collect();
        grids.push(Grid { name, rows });
    }
    Ok(grids)
}

fn text_cell(text: &str) -> Cell {
    match text.trim() {
        "" => Cell::Empty,
        text => Cell::Text(text.to_owned()),
    }
}

fn cell(data: &Data) -> Cell {
    match data {
        Data::Empty => Cell::Empty,
        Data::Int(value) => Cell::Number(*value as f64),
        Data::Float(value) => Cell::Number(*value),
        Data::Bool(value) => Cell::Bool(*value),
        Data::String(text) => text_cell(text),
        Data::DateTime(value) if value.is_datetime() => match value.as_datetime() {
            Some(moment) => Cell::Date(moment.date()),
            None => Cell::Number(value.as_f64()),
        },
        Data::DateTime(value) => Cell::Number(value.as_f64()),
        Data::DateTimeIso(text) => match text.get(..10).and_then(|d| d.parse().ok()) {
            Some(date) => Cell::Date(date),
            None => text_cell(text),
        },
        Data::DurationIso(text) => text_cell(text),
        Data::Error(error) => Cell::Text(error.to_string()),
    }
}

fn read_delimited(bytes: &[u8]) -> Result<(Format, Grid), TableError> {
    if bytes.starts_with(b"\xFF\xFE") || bytes.starts_with(b"\xFE\xFF") {
        return Err(TableError::UnknownEncoding);
    }
    if bytes.contains(&0) {
        return Err(TableError::Unsupported);
    }
    let (text, encoding) = decode(bytes)?;
    if text.trim_start().starts_with('<') {
        return Err(TableError::Unsupported);
    }
    if text.trim().is_empty() {
        return Err(TableError::Empty);
    }

    // The delimiter that splits the most lines into one same number of fields.
    let mut best: Option<((usize, usize), char, Vec<Row>)> = None;
    let mut damaged = false;
    for delimiter in ['\t', ';', ','] {
        let Some(rows) = split(&text, delimiter) else {
            damaged = true;
            continue;
        };
        let widths = || {
            rows.iter()
                .take(SAMPLE_ROWS)
                .map(|row| row.cells.len())
                .filter(|&width| width > 1)
        };
        let score = widths()
            .map(|width| (widths().filter(|&other| other == width).count(), width))
            .max();
        if let Some(score) = score
            && best.as_ref().is_none_or(|(top, ..)| score > *top)
        {
            best = Some((score, delimiter, rows));
        }
    }
    let Some((_, delimiter, rows)) = best else {
        return Err(if damaged {
            TableError::Damaged
        } else {
            TableError::NoDelimiter
        });
    };
    let grid = Grid {
        name: String::new(),
        rows,
    };
    Ok((
        Format::Delimited {
            delimiter,
            encoding,
        },
        grid,
    ))
}

/// `None` when a quoted field never ends.
fn split(text: &str, delimiter: char) -> Option<Vec<Row>> {
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let (mut line, mut first_line) = (1, 1);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            line += 1;
        }
        if quoted {
            match c {
                '"' if chars.next_if_eq(&'"').is_some() => field.push('"'),
                '"' => quoted = false,
                _ => field.push(c),
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == delimiter {
            cells.push(text_cell(&field));
            field.clear();
        } else if c == '\n' || c == '\r' {
            if c == '\r' {
                chars.next_if_eq(&'\n');
                line += 1;
            }
            cells.push(text_cell(&field));
            field.clear();
            rows.push(Row {
                number: first_line,
                cells: std::mem::take(&mut cells),
            });
            first_line = line;
        } else if c != '\u{1A}' {
            // 0x1A is the end of file mark of DOS programs.
            field.push(c);
        }
    }
    if quoted {
        return None;
    }
    if !field.is_empty() || !cells.is_empty() {
        cells.push(text_cell(&field));
        rows.push(Row {
            number: first_line,
            cells,
        });
    }
    Some(rows)
}

fn decode(bytes: &[u8]) -> Result<(String, TextEncoding), TableError> {
    let utf8 = if bytes.starts_with(b"\xEF\xBB\xBF") {
        Some(TextEncoding::Utf8Bom)
    } else {
        std::str::from_utf8(bytes).ok().map(|_| TextEncoding::Utf8)
    };
    if let Some(encoding) = utf8 {
        let text = encoding::decode(bytes, Charset::Utf8);
        return Ok((text.ok_or(TableError::UnknownEncoding)?, encoding));
    }

    let dos = |b: &u8| (0x80..=0x9A).contains(b);
    let windows = |b: &u8| (0xE0..=0xFA).contains(b);
    // A lone low byte is Windows punctuation; two in a row are a DOS Hebrew word.
    let dos_word = bytes.windows(2).any(|pair| pair.iter().all(dos));
    let count = |of: &dyn Fn(&u8) -> bool| bytes.iter().filter(|b| of(b)).count();
    let (text, encoding) = if dos_word && count(&dos) > count(&windows) {
        (encoding::decode(bytes, Charset::Cp862), TextEncoding::Cp862)
    } else if bytes.contains(&0xDF) {
        let text = encoding::decode(bytes, Charset::Iso8859_8);
        (text, TextEncoding::Iso8859_8)
    } else {
        let text = bytes.iter().map(|&b| encoding::cp1255(b)).collect();
        (text, TextEncoding::Windows1255)
    };
    Ok((text.ok_or(TableError::UnknownEncoding)?, encoding))
}

fn is_hebrew(c: char) -> bool {
    ('\u{0590}'..='\u{05FF}').contains(&c)
}

/// A final letter ends a word, so words that start with one were stored backwards.
fn hebrew_order(grids: &[Grid]) -> HebrewOrder {
    let is_final = |c: char| matches!(c, 'ך' | 'ם' | 'ן' | 'ף' | 'ץ');
    let (mut starts, mut ends) = (0_usize, 0_usize);
    let cells = grids.iter().flat_map(|g| &g.rows).flat_map(|r| &r.cells);
    for cell in cells {
        let Cell::Text(text) = cell else { continue };
        for word in text.split(|c| !is_hebrew(c)) {
            let mut letters = word.chars();
            if let (Some(first), Some(last)) = (letters.next(), letters.next_back()) {
                starts += usize::from(is_final(first));
                ends += usize::from(is_final(last));
            }
        }
    }
    if starts > ends {
        HebrewOrder::Visual
    } else {
        HebrewOrder::Logical
    }
}

/// Reverses a visually stored value, keeping numbers and Latin words readable.
fn logical(text: &str) -> String {
    if !text.chars().any(is_hebrew) {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text
        .chars()
        .rev()
        .map(|c| match c {
            '(' => ')',
            ')' => '(',
            '[' => ']',
            ']' => '[',
            other => other,
        })
        .collect();
    let mut start = 0;
    while start < chars.len() {
        if !chars[start].is_ascii_alphanumeric() {
            start += 1;
            continue;
        }
        let mut end = start;
        for (index, &c) in chars.iter().enumerate().skip(start) {
            if c.is_ascii_alphanumeric() {
                end = index;
            } else if !(c.is_ascii_punctuation() || c == ' ') {
                break;
            }
        }
        if chars.get(end + 1) == Some(&'%') {
            end += 1;
        }
        chars[start..=end].reverse();
        start = end + 1;
    }
    chars.into_iter().collect()
}

fn filled(row: &Row) -> usize {
    row.cells.iter().filter(|cell| !cell.is_empty()).count()
}

fn is_summary(row: &Row) -> bool {
    let mut cells = row.cells.iter().filter(|cell| !cell.is_empty());
    let Some(Cell::Text(first)) = cells.next() else {
        return false;
    };
    let first = first.to_lowercase();
    let hebrew = ["סה\"כ", "סה״כ", "סהכ", "סך הכל", "סך הכול", "סיכום"];
    let total = hebrew.iter().any(|word| first.starts_with(word))
        || matches!(first.trim_end_matches(':'), "total" | "grand total");
    total && cells.all(|cell| cell.number().is_some())
}

/// The index of the header: the first line about as wide as the table that holds only
/// names. Once two lines of values were passed the table has started without one.
fn find_header(rows: &[Row]) -> Option<usize> {
    let widths: Vec<usize> = rows
        .iter()
        .take(SAMPLE_ROWS)
        .map(filled)
        .filter(|&width| width > 1)
        .collect();
    let frequency = |width: usize| widths.iter().filter(|&&other| other == width).count();
    let typical = widths.iter().copied().max_by_key(|&w| (frequency(w), w))?;
    let needed = typical.div_ceil(2).max(2);
    let wide = |row: &Row| filled(row) >= needed && !is_summary(row);
    let names = |row: &Row| row.cells.iter().all(|c| c.is_empty() || c.is_label());

    for (index, row) in rows.iter().enumerate() {
        if row.number > HEADER_SEARCH_LINES {
            break;
        }
        if !wide(row) {
            continue;
        }
        if names(row) {
            return Some(index);
        }
        let next = rows[index + 1..].iter().find(|row| filled(row) > 0);
        if next.is_some_and(|next| wide(next) && !names(next)) {
            break;
        }
    }
    None
}

fn sheet(grid: Grid) -> Sheet {
    let Grid { name, mut rows } = grid;
    let header = find_header(&rows);
    let mut columns = Vec::new();
    let mut number = None;
    if let Some(index) = header {
        let row = &rows[index];
        number = Some(row.number);
        columns = row.cells.iter().map(Cell::text).collect();
        rows.drain(..=index);
    }
    rows.retain(|row| filled(row) > 0);
    let mut summary_lines = Vec::new();
    rows.retain(|row| {
        let summary = is_summary(row);
        if summary {
            summary_lines.push(row.number);
        }
        !summary
    });

    // Every row gets the same width, without empty columns on the right.
    let used = |cells: &[Cell]| {
        cells
            .iter()
            .rposition(|c| !c.is_empty())
            .map_or(0, |i| i + 1)
    };
    let named = columns
        .iter()
        .rposition(|name| !name.is_empty())
        .map_or(0, |i| i + 1);
    let width = rows
        .iter()
        .map(|row| used(&row.cells))
        .fold(named, usize::max);
    for row in &mut rows {
        row.cells.resize(width, Cell::Empty);
    }
    if number.is_some() {
        columns.resize(width, String::new());
    }
    let date_columns = date_columns(&rows);
    Sheet {
        name,
        header: number,
        columns,
        rows,
        summary_lines,
        date_columns,
    }
}
