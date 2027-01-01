//! Scan and preview of a חשבשבת foreign export folder: `movein.dat`, `heshin.dat` and
//! `heshin.prm`. The output may leave the machine over MCP, so it holds counts and sums only,
//! never a card name.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use auden_core::account::Side;
use auden_core::import::{ImportBatch, Issue, Severity};
use auden_import::heshbon::{self, HeshbonError, Layout};
use auden_import::table::TextEncoding;
use auden_import::uniform::Summary;
use auden_store::{counts_text, import_money, section_name, totals_text, validation_text};
use chrono::Datelike;
use sha2::{Digest as _, Sha256};

use super::{
    Loaded, PreviewArgs, Refusal, Request, Target, blocking, new_business, preview_new,
    require_absent, write_plan,
};
use crate::journal::CliError;

const MOVEMENTS: &str = "movein.dat";
const ACCOUNTS: &str = "heshin.dat";
const PARAMETERS: &str = "heshin.prm";
/// A damaged file can block on thousands of records.
const SHOWN_ISSUES: usize = 20;

/// The file of the folder by that name, in any letter case.
fn find(folder: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .map(|entry| entry.path())
}

pub(super) fn is_export(path: &Path) -> bool {
    path.is_dir() && find(path, MOVEMENTS).is_some()
}

struct Export {
    batch: ImportBatch,
    issues: Vec<Issue>,
    layout: Layout,
    encoding: TextEncoding,
    cards: usize,
    movements: usize,
    /// SHA-256 over the three files.
    fingerprint: String,
}

fn read(folder: &Path) -> Result<Export, Refusal> {
    let file = |name: &'static str| {
        find(folder, name).ok_or_else(|| HeshbonError::Io {
            path: folder.join(name),
            source: io::ErrorKind::NotFound.into(),
        })
    };
    let (movements, accounts) = (file(MOVEMENTS)?, file(ACCOUNTS)?);
    let parameters = find(folder, PARAMETERS).ok_or(HeshbonError::MissingFile("HESHIN.PRM"))?;
    let cards = heshbon::read_accounts(&accounts, None)?;
    let moved = heshbon::read_movements(&movements, None)?;

    let mut digest = Sha256::new();
    for (name, path) in [
        (MOVEMENTS, movements),
        (ACCOUNTS, accounts),
        (PARAMETERS, parameters),
    ] {
        let bytes = fs::read(&path).map_err(|source| HeshbonError::Io { path, source })?;
        digest.update(name);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    let mut fingerprint = String::new();
    for byte in digest.finalize() {
        let _ = write!(fingerprint, "{byte:02x}");
    }

    let mut batch = moved.batch;
    batch.accounts = cards.batch.accounts;
    batch.source.fingerprint.clone_from(&fingerprint);
    let mut issues = cards.issues;
    issues.extend(moved.issues);
    issues.extend(heshbon::add_missing_accounts(&mut batch));
    Ok(Export {
        batch,
        issues,
        layout: moved.summary.layout,
        encoding: moved.summary.encoding,
        cards: cards.summary.records,
        movements: moved.summary.records,
        fingerprint,
    })
}

/// Movements per year.
fn years(batch: &ImportBatch) -> BTreeMap<i32, usize> {
    let mut years = BTreeMap::new();
    for row in &batch.entries {
        *years.entry(row.value.date.year()).or_default() += 1;
    }
    years
}

fn source_text(export: &Export) -> String {
    let layout = match export.layout {
        Layout::ShortMovements => "קצר",
        _ => "מפורט",
    };
    let encoding = match export.encoding {
        TextEncoding::Windows1255 => "Windows-1255",
        TextEncoding::Cp862 => "CP862",
        TextEncoding::Iso8859_8 => "ISO-8859-8",
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => "UTF-8",
    };
    let (mut debit, mut credit) = (0_i128, 0_i128);
    for line in export.batch.entries.iter().flat_map(|row| &row.value.lines) {
        match line.side {
            Side::Debit => debit += i128::from(line.amount),
            Side::Credit => credit += i128::from(line.amount),
        }
    }
    let mut text = format!(
        "מבנה: חשבשבת, תנועות במבנה {layout}\nקידוד: {encoding}\nכרטיסים: {}\nתנועות: {}\n\
         שנים:\n",
        export.cards, export.movements
    );
    for (year, count) in years(&export.batch) {
        let _ = writeln!(text, "{year}: {count}");
    }
    let _ = writeln!(text, "סה\"כ חובה: {}", import_money(debit));
    let _ = writeln!(text, "סה\"כ זכות: {}", import_money(credit));
    text
}

pub(super) fn scan(path: &Path) -> Result<(), CliError> {
    let export = read(path)?;
    print!("{}", source_text(&export));
    let refused = blocking(&export.issues);
    if refused > 0 {
        println!("בעיות חוסמות: {refused}. הפירוט ב-import preview");
    }
    Ok(())
}

pub(super) fn preview(args: PreviewArgs, db_path: &Path) -> Result<(), CliError> {
    if args.entity.is_some() || args.template.is_some() {
        return Err(Refusal::NotTable.into());
    }
    if args.into != Some(Target::New) {
        return Err(Refusal::HeshbonIntoCurrent.into());
    }
    let (Some(number), Some(name)) = (&args.number, &args.name) else {
        return Err(Refusal::HeshbonBusiness.into());
    };
    let mut export = read(&args.path)?;
    let found = years(&export.batch);
    let asked = args.years();
    if !found.is_empty() && !asked.is_empty() && !asked.iter().any(|y| found.contains_key(y)) {
        let listed: Vec<_> = found.keys().map(i32::to_string).collect();
        return Err(Refusal::NoSuchYears(listed.join(", ")).into());
    }
    // An export is of one tax year, with a few movements dated outside it.
    let year = found
        .iter()
        .max_by_key(|&(_, count)| count)
        .map_or_else(i32::default, |(&year, _)| year);
    let mut summary = Summary {
        vat_number: number.clone(),
        year: asked.first().copied().unwrap_or(year),
        business_name: name.trim().to_owned(),
        records: Vec::new(),
    };
    let business = new_business(&summary)?.number;
    summary.vat_number = business.to_string();
    let request = Request {
        path: fs::canonicalize(&args.path)?,
        into: Target::New,
        business,
        years: asked,
        scope: args.scope,
        table: None,
    };
    require_absent(&auden_store::BusinessDb::open(db_path)?, &request.business)?;
    let source = source_text(&export);
    let mut loaded = Loaded {
        batch: std::mem::take(&mut export.batch),
        issues: export.issues,
        year: summary.year,
        table: None,
    };
    request.keep_asked(&mut loaded);
    let batch = &loaded.batch;
    let plan = preview_new(&summary, batch)?;
    let mut issues = loaded.issues.clone();
    issues.extend(plan.issues.iter().cloned());

    print!("{source}");
    println!("טביעת אצבע (SHA-256): {}", export.fingerprint);
    println!("יעד: עסק חדש {}", request.business);
    print!("{}", counts_text(batch, &plan));
    print!("{}", totals_text(batch));
    print!("{}", validation_text(&issues));
    let serious: Vec<_> = issues
        .iter()
        .filter(|i| i.severity != Severity::Warning)
        .collect();
    for issue in serious.iter().take(SHOWN_ISSUES) {
        // Messages of the book may quote a row, so only the reader's are said.
        let reason = if loaded.issues.contains(issue) {
            &issue.message
        } else {
            "שורה לא תקינה"
        };
        println!("{}: {reason}", section_name(issue.section));
    }
    if serious.len() > SHOWN_ISSUES {
        println!("ועוד {} בעיות", serious.len() - SHOWN_ISSUES);
    }
    if blocking(&issues) > 0 {
        return Err(Refusal::Blocked(blocking(&issues)).into());
    }

    let basis = format!(
        "{}\n{}\n{batch:?}",
        export.fingerprint, summary.business_name
    );
    let token = write_plan(&request, &basis, db_path)?;
    println!("תוכנית: {token}");
    Ok(())
}
