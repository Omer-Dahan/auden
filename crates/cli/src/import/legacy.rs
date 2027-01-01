//! Scan, preview and run of a legacy SQL Anywhere book file. The output may leave the machine over
//! MCP, so it holds table names, counts and sums only, never a value that names anybody.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use auden_core::account::Side;
use auden_core::business::{BusinessNumber, BusinessType};
use auden_core::import::{ImportBatch, ImportOpening, Issue, Mapping, Row, Severity};
use auden_core::report::Period;
use auden_import::ledger::{self, Params, Reading};
use auden_import::sa12::{self, Book};
use auden_import::uniform::Summary;
use auden_store::{
    BookDb, BusinessDb, Plan, StoreError, counts_text, import_money, report_text, section_name,
    totals_text, validation_text,
};
use chrono::{Datelike, NaiveDate};
use sha2::{Digest as _, Sha256};

use super::{
    Loaded, PreviewArgs, Refusal, Request, Scope, Target, blocking, new_business, preview_new,
    require_absent, write_plan,
};
use crate::journal::CliError;

/// The book a preview is tried out in. The file does not say which business number it will get,
/// and the trial is thrown away.
const TRIAL_NUMBER: &str = "000000018";

pub(super) enum Kind {
    Legacy,
    SqlServer,
    Other,
}

const EXPERIMENTAL: &str = "מקור ניסיוני: הנתונים נקראו ישירות מקובץ מסד הנתונים. \
     עד שיושוו לייצוא בלתי תלוי של אותו עסק אין להסתמך עליהם";

pub(super) fn is_legacy_system(system: &str) -> bool {
    system.starts_with("sa12-")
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
    params: Params,
    /// The first year that is imported.
    start: i32,
}

/// Reads the file for a request. Years without a single entry are refused.
pub(super) fn load(request: &Request) -> Result<Legacy, CliError> {
    let Source {
        mut reading,
        sha256,
        ..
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
    let first = years.first().copied().unwrap_or_default();
    let last = years.last().copied().unwrap_or_default();
    let chosen = match (asked.first(), request.scope) {
        (Some(&year), _) => year,
        (None, Scope::Year) => last,
        (None, _) => first,
    };
    if chosen > first {
        add_openings(&mut reading.batch, chosen)?;
    }
    Ok(Legacy {
        params: reading.params,
        start: chosen.max(first),
        mapped: reading.issues.clone(),
        sha256,
        zero_rows: reading.zero_rows,
        loaded: Loaded {
            year: last,
            batch: reading.batch,
            issues: reading.issues,
            table: None,
        },
    })
}

/// The balance of every account before `year`, as that year's opening balance. Every voucher
/// has one date and balances, so the openings balance too.
fn add_openings(batch: &mut ImportBatch, year: i32) -> Result<(), CliError> {
    let mut balances = BTreeMap::<u32, i128>::new();
    let earlier = batch
        .entries
        .iter()
        .filter(|row| row.value.date.year() < year);
    for line in earlier.flat_map(|row| &row.value.lines) {
        let amount = i128::from(line.amount);
        *balances.entry(line.account).or_default() += match line.side {
            Side::Debit => amount,
            Side::Credit => -amount,
        };
    }
    for (account, balance) in balances.into_iter().filter(|&(_, balance)| balance != 0) {
        let side = if balance > 0 {
            Side::Debit
        } else {
            Side::Credit
        };
        let amount = i64::try_from(balance.unsigned_abs())
            .map_err(|_| StoreError::from(auden_core::journal::JournalError::Overflow))?;
        batch.openings.push(Row {
            key: format!("{year}-{account}"),
            value: ImportOpening {
                year,
                account,
                side,
                amount,
            },
        });
    }
    Ok(())
}

pub(super) fn execute(request: &Request, token: &str, db_path: &Path) -> Result<(), CliError> {
    let mut legacy = load(request)?;
    request.keep_asked(&mut legacy.loaded);
    let batch = &legacy.loaded.batch;
    if request.token(&format!("{}{batch:?}", legacy.sha256))? != token {
        return Err(Refusal::StalePlan.into());
    }
    if blocking(&legacy.loaded.issues) > 0 {
        return Err(Refusal::Blocked(blocking(&legacy.loaded.issues)).into());
    }

    let params = &legacy.params;
    let summary = Summary {
        vat_number: format!("{:0>9}", params.number),
        year: legacy.start,
        business_name: params.name.clone(),
        records: Vec::new(),
    };
    let mut business = new_business(&summary)?;
    business.address = [params.street.as_str(), params.city.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let db = BusinessDb::open(db_path)?;
    require_absent(&db, &business.number)?;
    // Tried out first, so that a refused import never registers the business.
    let trial = preview_new(&summary, batch)?;
    if blocking(&trial.issues) > 0 {
        return Err(Refusal::Blocked(blocking(&trial.issues)).into());
    }

    db.add_business(&business)?;
    let written = db
        .open_book(&business.number)
        .map_err(CliError::from)
        .and_then(|book| write(&book, &legacy));
    match written {
        Ok((run, report)) => {
            println!("ריצת ייבוא {run} הושלמה בעסק {}", business.number);
            print!("{report}");
            Ok(())
        }
        Err(error) => {
            discard(&db, &business.number)?;
            Err(error)
        }
    }
}

/// Writes the batch in one transaction and saves the report of the run.
fn write(book: &BookDb, legacy: &Legacy) -> Result<(i64, String), CliError> {
    let batch = &legacy.loaded.batch;
    let mapping = Mapping::default();
    let store_token = book.preview_import(batch, &mapping)?.token;
    let done = book.run_import(batch, &mapping, &store_token)?;
    let report = report(book, legacy, &done.plan)?;
    book.save_import_report(done.id, &report)?;
    Ok((done.id, report))
}

/// Takes away a business whose run failed.
pub(super) fn discard(db: &BusinessDb, number: &BusinessNumber) -> Result<(), CliError> {
    // Refused only when the failure came after the batch was committed.
    if db.delete_business(number).is_err() {
        let book = db.open_book(number)?;
        for run in book.import_runs()? {
            if run.undone_at.is_none() {
                book.undo_import(run.id)?;
            }
        }
        drop(book);
        db.remove_imported_business(number)?;
    }
    Ok(())
}

/// The report holds no name, since the command line may pass it on.
fn report(book: &BookDb, legacy: &Legacy, plan: &Plan) -> Result<String, CliError> {
    let batch = &legacy.loaded.batch;
    let mut issues = legacy.loaded.issues.clone();
    issues.extend(plan.issues.iter().cloned());
    for issue in &mut issues {
        // Messages of the book may quote a row.
        if !legacy.mapped.contains(issue) {
            issue.message = "שורה לא תקינה".to_owned();
        }
    }
    let balances = book.import_balances(batch, legacy.loaded.year)?;
    let mut report = report_text(batch, plan, &issues, Some(&balances));
    report += &totals_text(batch);
    let _ = writeln!(report, "שורות ללא סכום שהושמטו: {}", legacy.zero_rows);
    report += &sides_text(book, legacy)?;
    let _ = writeln!(report, "{EXPERIMENTAL}");
    Ok(report)
}

/// The debit and credit totals of the imported movements, in the source and in the book.
fn sides_text(book: &BookDb, legacy: &Legacy) -> Result<String, CliError> {
    let entries = &legacy.loaded.batch.entries;
    let (mut debit, mut credit) = (0_i128, 0_i128);
    for line in entries.iter().flat_map(|row| &row.value.lines) {
        match line.side {
            Side::Debit => debit += i128::from(line.amount),
            Side::Credit => credit += i128::from(line.amount),
        }
    }
    let from = NaiveDate::from_ymd_opt(legacy.start, 1, 1).unwrap_or(NaiveDate::MIN);
    let to = NaiveDate::from_ymd_opt(legacy.loaded.year.max(legacy.start), 12, 31)
        .unwrap_or(NaiveDate::MAX);
    let period = Period::new(from, to).map_err(StoreError::from)?;
    let found = book.opened_trial_balance(period)?.totals;
    let matches = i128::from(found.debit) == debit && i128::from(found.credit) == credit;
    Ok(format!(
        "סה\"כ תנועות | חובה | זכות\nמקור | {} | {}\nספר | {} | {}\nסה\"כ התנועות {} למקור\n",
        import_money(debit),
        import_money(credit),
        import_money(found.debit.into()),
        import_money(found.credit.into()),
        if matches {
            "תואם"
        } else {
            "אינו תואם"
        },
    ))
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
        name: None,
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
