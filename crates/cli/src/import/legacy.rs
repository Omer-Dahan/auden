//! Scan and preview of a legacy SQL Anywhere book file. The output may leave the machine over
//! MCP, so it holds table names, counts and sums only, never a value that names anybody.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use auden_core::business::{BusinessNumber, BusinessType};
use auden_core::import::{Issue, Severity};
use auden_import::ledger::{self, Reading};
use auden_import::sa12::{self, Book};
use auden_import::uniform::Summary;
use auden_store::{
    StoreError, counts_text, import_money, section_name, totals_text, validation_text,
};
use chrono::Datelike;
use sha2::{Digest as _, Sha256};

use super::{Loaded, PreviewArgs, Refusal, Request, Target, blocking, preview_new, write_plan};
use crate::journal::CliError;

/// The book a preview is tried out in. The file does not say which business number it will get,
/// and the trial is thrown away.
const TRIAL_NUMBER: &str = "000000018";

pub(super) enum Kind {
    Legacy,
    SqlServer,
    Other,
}

/// What the first bytes of a file say it is. A file that cannot be read is `Other`, and is
/// left to the reader that reports why.
pub(super) fn kind(path: &Path) -> Kind {
    let mut start = Vec::new();
    let read = File::open(path).and_then(|file| file.take(64).read_to_end(&mut start));
    if read.is_err() {
        return Kind::Other;
    }
    if sa12::has_header(&start) {
        Kind::Legacy
    // A data file opens with its file header page, a backup with a tape header.
    } else if start.starts_with(&[0x01, 0x0F, 0, 0]) || start.starts_with(b"TAPE\0\0") {
        Kind::SqlServer
    } else {
        Kind::Other
    }
}

pub(super) fn is_legacy(path: &Path) -> bool {
    path.is_file() && matches!(kind(path), Kind::Legacy)
}

struct Source {
    book: Book,
    reading: Reading,
    sha256: String,
}

fn read(path: &Path) -> Result<Source, Refusal> {
    // Hashed and parsed from the same bytes.
    let bytes = sa12::read_bytes(path)?;
    let mut sha256 = String::new();
    for byte in Sha256::digest(&bytes) {
        let _ = write!(sha256, "{byte:02x}");
    }
    let book = sa12::parse(&bytes)?;
    let reading = ledger::map(&book);
    Ok(Source {
        book,
        reading,
        sha256,
    })
}

pub(super) struct Legacy {
    pub loaded: Loaded,
    /// Issues of the mapper, whose messages name no one.
    mapped: Vec<Issue>,
    sha256: String,
    zero_rows: usize,
}

/// Reads the file for a request. Years without a single entry are refused.
pub(super) fn load(request: &Request) -> Result<Legacy, CliError> {
    let Source {
        reading, sha256, ..
    } = read(&request.path)?;
    let mut years: Vec<i32> = reading
        .batch
        .entries
        .iter()
        .map(|row| row.value.date.year())
        .collect();
    years.sort_unstable();
    years.dedup();
    let asked = &request.years;
    // With no entry at all there is nothing to choose from, and the issues say why.
    if !years.is_empty() && !asked.is_empty() && !asked.iter().any(|year| years.contains(year)) {
        let listed: Vec<_> = years.iter().map(i32::to_string).collect();
        return Err(Refusal::NoSuchYears(listed.join(", ")).into());
    }
    Ok(Legacy {
        mapped: reading.issues.clone(),
        sha256,
        zero_rows: reading.zero_rows,
        loaded: Loaded {
            year: years.last().copied().unwrap_or_default(),
            batch: reading.batch,
            issues: reading.issues,
            table: None,
        },
    })
}

pub(super) fn scan(path: &Path) -> Result<(), CliError> {
    let Source { book, reading, .. } = read(path)?;
    println!("מבנה: מסד נתונים SQL Anywhere");
    println!("טבלאות עסקיות: {}", book.tables().count());
    println!("טבלאות עם שורות:");
    for (name, table) in book.tables().filter(|(_, table)| !table.is_empty()) {
        println!("{name}: {}", table.len());
    }
    let summary = &reading.summary;
    println!("שנים ב-t_acc:");
    for (year, count) in &summary.years {
        println!("{year}: {count}");
    }
    println!("פקודות יומן: {}", summary.vouchers);
    if summary.open_rows > 0 {
        println!("שורות שלא נסגרו לפקודה: {}", summary.open_rows);
    }
    println!("סה\"כ חובה: {}", import_money(summary.debit));
    println!("סה\"כ זכות: {}", import_money(summary.credit));
    println!("חשבונות עם תנועה: {}", summary.accounts.len());
    let refused = blocking(&reading.issues);
    if refused > 0 {
        println!("בעיות חוסמות: {refused}. הפירוט ב-import preview");
    }
    Ok(())
}

pub(super) fn preview(args: PreviewArgs, db_path: &Path) -> Result<(), CliError> {
    if args.entity.is_some() || args.template.is_some() {
        return Err(Refusal::NotTable.into());
    }
    if args.into == Some(Target::Current) {
        return Err(Refusal::LegacyIntoCurrent.into());
    }
    let business =
        BusinessNumber::parse(TRIAL_NUMBER, BusinessType::Licensed).map_err(StoreError::from)?;
    let request = Request {
        path: fs::canonicalize(&args.path)?,
        into: Target::New,
        business,
        years: args.years(),
        scope: args.scope,
        table: None,
    };
    // The same filtering of years and scope that every request gets.
    let mut legacy = load(&request)?;
    request.keep_asked(&mut legacy.loaded);
    let batch = &legacy.loaded.batch;

    // The books are not opened: a new one is tried out in a folder that is thrown away.
    let trial = Summary {
        vat_number: TRIAL_NUMBER.to_owned(),
        year: legacy.loaded.year,
        business_name: String::new(),
        records: Vec::new(),
    };
    let plan = preview_new(&trial, batch)?;
    let mut issues = legacy.loaded.issues.clone();
    issues.extend(plan.issues.iter().cloned());

    println!("מקור: {}", batch.source.system);
    println!("טביעת אצבע (SHA-256): {}", legacy.sha256);
    println!("יעד: עסק חדש");
    print!("{}", counts_text(batch, &plan));
    print!("{}", totals_text(batch));
    println!("שורות ללא סכום שהושמטו: {}", legacy.zero_rows);
    print!("{}", validation_text(&issues));
    for issue in issues.iter().filter(|i| i.severity != Severity::Warning) {
        // Messages of the book may quote a row, so only the mapper's are said.
        let reason = if legacy.mapped.contains(issue) {
            &issue.message
        } else {
            "שורה לא תקינה"
        };
        println!("{}: {reason}", section_name(issue.section));
    }
    if blocking(&issues) > 0 {
        return Err(Refusal::Blocked(blocking(&issues)).into());
    }

    let basis = format!("{}{batch:?}", legacy.sha256);
    let token = write_plan(&request, &basis, db_path)?;
    println!("תוכנית: {token}");
    Ok(())
}
