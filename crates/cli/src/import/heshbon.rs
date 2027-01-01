//! Scan, preview and run of a חשבשבת foreign export folder: `movein.dat`, `heshin.dat` and
//! `heshin.prm`. The output may leave the machine over MCP, so it holds counts and sums only,
//! never a card name.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use auden_core::account::Side;
use auden_core::import::{ImportBatch, Issue, Mapping, Severity};
use auden_core::report::Period;
use auden_import::heshbon::{self, HeshbonError, Layout};
use auden_import::table::TextEncoding;
use auden_import::uniform::Summary;
use auden_store::{
    BookDb, BusinessDb, Plan, StoreError, counts_text, import_money, report_text, section_name,
    totals_text, validation_text,
};
use chrono::{Datelike, NaiveDate};
use sha2::{Digest as _, Sha256};

use super::legacy;
use super::{
    Loaded, PreviewArgs, Refusal, Request, Target, blocking, new_business, preview_new,
    require_absent, save_plan,
};
use crate::journal::CliError;

const MOVEMENTS: &str = "movein.dat";
const ACCOUNTS: &str = "heshin.dat";
const PARAMETERS: &str = "heshin.prm";
/// A damaged file can block on thousands of records.
const SHOWN_ISSUES: usize = 20;
const EXPERIMENTAL: &str = "מקור ניסיוני: הנתונים נקראו מקובצי ייצוא של חשבשבת. \
     עד שיושוו לדוחות של אותו עסק אין להסתמך עליהם";

pub(super) fn is_heshbon_system(system: &str) -> bool {
    system == "heshbon"
}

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

/// The business to create, and the export cut down to what the request asks for. Preview and
/// run both go through here, so that they describe the same import.
fn load(request: &Request, mut export: Export) -> Result<(Summary, Loaded), CliError> {
    let found = years(&export.batch);
    let asked = &request.years;
    if !found.is_empty() && !asked.is_empty() && !asked.iter().any(|y| found.contains_key(y)) {
        let listed: Vec<_> = found.keys().map(i32::to_string).collect();
        return Err(Refusal::NoSuchYears(listed.join(", ")).into());
    }
    // An export is of one tax year, with a few movements dated outside it.
    let year = found
        .iter()
        .max_by_key(|&(_, count)| count)
        .map_or_else(i32::default, |(&year, _)| year);
    let summary = Summary {
        vat_number: request.business.to_string(),
        year: asked.first().copied().unwrap_or(year),
        business_name: request.name.clone().unwrap_or_default(),
        records: Vec::new(),
    };
    let mut loaded = Loaded {
        batch: std::mem::take(&mut export.batch),
        issues: export.issues,
        year: summary.year,
        table: None,
    };
    request.keep_asked(&mut loaded);
    Ok((summary, loaded))
}

/// What a plan was made from.
fn basis(fingerprint: &str, batch: &ImportBatch) -> String {
    format!("{fingerprint}\n{batch:?}")
}

pub(super) fn execute(request: &Request, token: &str, db_path: &Path) -> Result<(), CliError> {
    let export = read(&request.path)?;
    let fingerprint = export.fingerprint.clone();
    let (summary, loaded) = load(request, export)?;
    if request.token(&basis(&fingerprint, &loaded.batch))? != token {
        return Err(Refusal::StalePlan.into());
    }
    if blocking(&loaded.issues) > 0 {
        return Err(Refusal::Blocked(blocking(&loaded.issues)).into());
    }
    let db = BusinessDb::open(db_path)?;
    require_absent(&db, &request.business)?;
    // Tried out first, so that a refused import never registers the business.
    let trial = preview_new(&summary, &loaded.batch)?;
    if blocking(&trial.issues) > 0 {
        return Err(Refusal::Blocked(blocking(&trial.issues)).into());
    }

    db.add_business(&new_business(&summary)?)?;
    let written = db
        .open_book(&request.business)
        .map_err(CliError::from)
        .and_then(|book| write(&book, &loaded));
    match written {
        Ok((run, report)) => {
            println!("ריצת ייבוא {run} הושלמה בעסק {}", request.business);
            print!("{report}");
            Ok(())
        }
        Err(error) => {
            legacy::discard(&db, &request.business)?;
            Err(error)
        }
    }
}

/// Writes the batch in one transaction and saves the report of the run.
fn write(book: &BookDb, loaded: &Loaded) -> Result<(i64, String), CliError> {
    let mapping = Mapping::default();
    let store_token = book.preview_import(&loaded.batch, &mapping)?.token;
    let done = book.run_import(&loaded.batch, &mapping, &store_token)?;
    let report = report(book, loaded, &done.plan)?;
    book.save_import_report(done.id, &report)?;
    Ok((done.id, report))
}

/// The report holds no name, since the command line may pass it on.
fn report(book: &BookDb, loaded: &Loaded, plan: &Plan) -> Result<String, CliError> {
    let batch = &loaded.batch;
    let mut issues = loaded.issues.clone();
    // Messages of the book may quote a row.
    issues.extend(plan.issues.iter().cloned().map(|mut issue| {
        if !loaded.issues.contains(&issue) {
            issue.message = "שורה לא תקינה".to_owned();
        }
        issue
    }));
    let balances = book.import_balances(batch, loaded.year)?;
    let mut report = report_text(batch, plan, &issues, Some(&balances));
    report += &totals_text(batch);
    report += &sides_text(book, batch)?;
    let _ = writeln!(report, "{EXPERIMENTAL}");
    Ok(report)
}

/// The debit and credit totals of the movements of each year, in the source and in the book.
fn sides_text(book: &BookDb, batch: &ImportBatch) -> Result<String, CliError> {
    let mut source = BTreeMap::<i32, (i128, i128)>::new();
    for row in &batch.entries {
        let (debit, credit) = source.entry(row.value.date.year()).or_default();
        for line in &row.value.lines {
            match line.side {
                Side::Debit => *debit += i128::from(line.amount),
                Side::Credit => *credit += i128::from(line.amount),
            }
        }
    }
    let mut text = "שנה | חובה במקור | זכות במקור | חובה בספר | זכות בספר\n".to_owned();
    let mut matches = true;
    for (year, (debit, credit)) in source {
        let day = |month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap_or_default();
        let period = Period::new(day(1, 1), day(12, 31)).map_err(StoreError::from)?;
        let found = book.opened_trial_balance(period)?.totals;
        matches &= i128::from(found.debit) == debit && i128::from(found.credit) == credit;
        let _ = writeln!(
            text,
            "{year} | {} | {} | {} | {}",
            import_money(debit),
            import_money(credit),
            import_money(found.debit.into()),
            import_money(found.credit.into()),
        );
    }
    let verdict = if matches {
        "תואם"
    } else {
        "אינו תואם"
    };
    let _ = writeln!(text, "סה\"כ התנועות {verdict} למקור");
    Ok(text)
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
    // The plan file holds the name on one line.
    let name = name.replace(char::is_control, " ").trim().to_owned();
    // The kind of the business, and so the form of its number, follows from the number.
    let business = new_business(&Summary {
        vat_number: number.clone(),
        year: 0,
        business_name: String::new(),
        records: Vec::new(),
    })?
    .number;
    let request = Request {
        path: fs::canonicalize(&args.path)?,
        into: Target::New,
        business,
        years: args.years(),
        scope: args.scope,
        table: None,
        name: Some(name),
    };
    require_absent(&BusinessDb::open(db_path)?, &request.business)?;
    let export = read(&args.path)?;
    let source = source_text(&export);
    let fingerprint = export.fingerprint.clone();
    let (summary, loaded) = load(&request, export)?;
    let batch = &loaded.batch;
    let plan = preview_new(&summary, batch)?;
    let mut issues = loaded.issues.clone();
    issues.extend(plan.issues.iter().cloned());

    print!("{source}");
    println!("טביעת אצבע (SHA-256): {fingerprint}");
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

    save_plan(&request, &basis(&fingerprint, batch), db_path)
}
