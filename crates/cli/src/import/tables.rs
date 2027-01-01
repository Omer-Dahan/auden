//! Import of single table files. What is printed holds column names, counts and totals; an
//! example shows only the shape of a value.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;
use auden_core::import::{Digest, ImportBatch, Issue, Mapping, Section, Severity};
use auden_import::columns::{
    self, Built, ColumnMapping, Detection, Entity, Field, Options, REASON_COLUMN,
};
use auden_import::table::{self, Cell, Sheet};
use auden_store::{
    BookDb, BusinessDb, ImportTemplate, Plan, RowAction, StoreError, counts_text, create_data_file,
    section_name, totals_text, validation_text,
};
use chrono::{Datelike, NaiveDate};
use clap::builder::PossibleValuesParser;
use clap::{Args, Subcommand};

use super::{
    Loaded, OPTIONS_TEMPLATE, PreviewArgs, Refusal, Request, Scope, TEMPLATE, Target, blocking,
    open_book, save_plan,
};
use crate::journal::CliError;

const EXAMPLE_LENGTH: usize = 20;
const LISTED_ROWS: usize = 10;

#[derive(Args)]
pub struct MapArgs {
    /// קובץ xls, xlsx או טקסט מופרד
    #[arg(value_name = "קובץ")]
    path: PathBuf,
    /// סוג הנתונים בקובץ, במקום הזיהוי האוטומטי
    #[arg(long, value_name = "סוג", value_parser = entity_codes())]
    entity: Option<String>,
    /// שיוך בצורה עמודה=שדה, ולביטול שיוך עמודה=-. אפשר לחזור על האפשרות
    #[arg(long, value_name = "שיוך")]
    set: Vec<String>,
    /// שם התבנית
    #[arg(long, value_name = "שם")]
    save: String,
}

#[derive(Subcommand)]
pub enum TemplateCommand {
    /// רשימת התבניות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> import template list"
    )]
    List,
    /// השיוכים של תבנית
    #[command(
        help_template = TEMPLATE,
        override_usage = "auden --book <מספר עסק> import template show <שם>"
    )]
    Show {
        /// שם התבנית
        #[arg(value_name = "שם")]
        name: String,
    },
}

pub fn entity_codes() -> PossibleValuesParser {
    PossibleValuesParser::new(Entity::ALL.map(Entity::code))
}

/// What a table run needs beyond the batch.
pub struct TableRun {
    sheet: Sheet,
    origins: BTreeMap<(Section, String), Vec<u32>>,
}

impl TableRun {
    /// Writes the source rows that were not stored, with the reason of each, next to the book.
    /// `None` when there are none.
    pub fn write_rejected(
        &self,
        book: &Path,
        name: &str,
        plan: &Plan,
        issues: &[Issue],
    ) -> Result<Option<PathBuf>, CliError> {
        let mut reasons = BTreeMap::<u32, BTreeSet<&str>>::new();
        let refused: BTreeSet<(Section, &str)> = plan
            .rows
            .iter()
            .filter(|row| !matches!(row.action, RowAction::Create | RowAction::Skip))
            .map(|row| (row.section, row.key.as_str()))
            .collect();
        for issue in issues.iter().filter(|i| i.severity != Severity::Warning) {
            // A row that could not be read is known by its number only.
            let unread = issue.key.strip_prefix("row ").and_then(|n| n.parse().ok());
            let rows = match unread {
                Some(number) => vec![number],
                None if refused.contains(&(issue.section, issue.key.as_str())) => self
                    .origins
                    .get(&(issue.section, issue.key.clone()))
                    .cloned()
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            for row in rows {
                reasons.entry(row).or_default().insert(&issue.message);
            }
        }
        if reasons.is_empty() {
            return Ok(None);
        }

        // The reason column of a corrected file is replaced, not repeated.
        let kept: Vec<usize> = (0..self.sheet.columns.len())
            .filter(|&at| self.sheet.columns[at].trim() != REASON_COLUMN)
            .collect();
        let mut text = '\u{FEFF}'.to_string();
        let header = kept.iter().map(|&at| self.sheet.columns[at].clone());
        line(&mut text, header.chain([REASON_COLUMN.to_owned()]));
        for row in &self.sheet.rows {
            let Some(found) = reasons.get(&row.number) else {
                continue;
            };
            let cells = kept
                .iter()
                .map(|&at| row.cells.get(at).map(safe_text).unwrap_or_default());
            let reason = found.iter().copied().collect::<Vec<_>>().join("; ");
            line(&mut text, cells.chain([reason]));
        }
        let stem = book.file_stem().unwrap_or_default().to_string_lossy();
        let file = book.with_file_name(format!("{stem}-rejected-{name}.csv"));
        create_data_file(&file)?;
        fs::write(&file, text)?;
        Ok(Some(file))
    }
}

fn line(text: &mut String, fields: impl Iterator<Item = String>) {
    let quoted: Vec<String> = fields
        .map(|field| format!("\"{}\"", field.replace('"', "\"\"")))
        .collect();
    text.push_str(&quoted.join(","));
    text.push_str("\r\n");
}

/// The text of a cell, kept from being run as a formula by a spreadsheet.
fn safe_text(cell: &Cell) -> String {
    let text = cell.text();
    match cell {
        Cell::Text(_) if text.starts_with(['=', '@']) => format!("'{text}"),
        _ => text,
    }
}

fn read_sheet(path: &Path) -> Result<Sheet, Refusal> {
    let workbook = table::read(path)?;
    Ok(columns::sheet_of(&workbook)?.clone())
}

fn build(
    request: &Request,
    sheet: &Sheet,
    mapping: &ColumnMapping,
    book: &BookDb,
) -> Result<Built, CliError> {
    if matches!(mapping.entity, Entity::Bank | Entity::StockCount) {
        return Err(Refusal::NotImportable(mapping.entity.label()).into());
    }
    let mut fingerprint = Digest::default();
    fingerprint.add(&format!("{sheet:?}"));
    let options = Options {
        fingerprint: fingerprint.hex(),
        year: match request.years.as_slice() {
            [year] => Some(*year),
            _ => None,
        },
        vat_rate: book.vat_rate()?,
    };
    Ok(mapping.build(sheet, &options).map_err(Refusal::from)?)
}

/// The year of the first balance or movement.
fn first_year(batch: &ImportBatch) -> i32 {
    let openings = batch.openings.iter().map(|row| row.value.year);
    let entries = batch.entries.iter().map(|row| row.value.date.year());
    openings.chain(entries).min().unwrap_or_default()
}

pub(super) fn load(
    request: &Request,
    saved: &BTreeMap<String, String>,
    book: &BookDb,
) -> Result<Loaded, CliError> {
    let sheet = read_sheet(&request.path)?;
    let mapping = ColumnMapping::from_fields(&sheet, saved).ok_or(Refusal::UnknownPlan)?;
    let built = build(request, &sheet, &mapping, book)?;
    Ok(Loaded {
        year: first_year(&built.batch),
        batch: built.batch,
        issues: built.issues,
        table: Some(TableRun {
            sheet,
            origins: built.origins,
        }),
    })
}

/// A mapping and where it came from.
struct Chosen {
    mapping: ColumnMapping,
    detection: Option<Detection>,
    template: Option<String>,
}

/// The named template, else the one saved for files of this shape, else the dictionary.
fn choose(
    sheet: &Sheet,
    book: &BookDb,
    entity: Option<&str>,
    name: Option<&str>,
) -> Result<Chosen, CliError> {
    let entity = entity.and_then(Entity::from_code);
    let found = match name {
        Some(name) => Some(find_template(book, name)?),
        None => match columns::signature(sheet) {
            Some(signature) => book.import_template_for(&signature)?,
            None => None,
        },
    };
    let saved = found.and_then(|template| {
        let mapping = ColumnMapping::from_fields(sheet, &template.mapping)?;
        let fits = entity.is_none_or(|entity| entity == mapping.entity);
        fits.then_some((mapping, template.name))
    });
    if let Some((mapping, name)) = saved {
        return Ok(Chosen {
            mapping,
            detection: None,
            template: Some(name),
        });
    }
    let detection = entity.is_none().then(|| columns::detect(sheet));
    let entity = entity.or(detection.as_ref().map(|d| d.entity));
    Ok(Chosen {
        mapping: ColumnMapping::propose(sheet, entity.unwrap_or(Entity::Journal)),
        detection,
        template: None,
    })
}

fn find_template(book: &BookDb, name: &str) -> Result<ImportTemplate, CliError> {
    book.import_templates()?
        .into_iter()
        .find(|template| template.name == name.trim())
        .ok_or_else(|| Refusal::UnknownTemplate(name.to_owned()).into())
}

/// Digits and letters are replaced, so that the format shows and the value does not.
fn shape(cell: &Cell) -> String {
    cell.text()
        .chars()
        .take(EXAMPLE_LENGTH)
        .map(|c| match c {
            '0'..='9' => '9',
            'א'..='ת' => 'א',
            c if c.is_alphabetic() => 'x',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

fn describe(chosen: &Chosen, sheet: &Sheet) -> String {
    let mapping = &chosen.mapping;
    let mut text = format!(
        "סוג: {} ({})\n",
        mapping.entity.label(),
        mapping.entity.code()
    );
    if let Some(detection) = &chosen.detection {
        let _ = writeln!(
            text,
            "זיהוי: ביטחון {}. {}",
            detection.confidence, detection.reason
        );
    }
    if let Some(name) = &chosen.template {
        let _ = writeln!(text, "תבנית: {name}");
    }
    for rule in mapping.rules(sheet) {
        let _ = writeln!(text, "{rule}");
    }
    text.push_str("עמודה | דוגמה | שדה | מצב\n");
    let mut columns: Vec<_> = mapping.columns.iter().enumerate().collect();
    columns.sort_by_key(|(_, column)| column.field.is_some());
    for (at, column) in columns {
        let example = sheet
            .rows
            .iter()
            .filter_map(|row| row.cells.get(at))
            .find(|cell| **cell != Cell::Empty)
            .map(shape)
            .unwrap_or_default();
        let (field, state) = match column.field {
            Some(field) => (field.code(), "ממופה".to_owned()),
            None => {
                let candidates: Vec<_> = column.candidates.iter().map(|f| f.code()).collect();
                let state = match candidates.as_slice() {
                    [] => "פתוח".to_owned(),
                    some => format!("פתוח, אולי: {}", some.join(", ")),
                };
                ("-", state)
            }
        };
        let _ = writeln!(text, "{} | {example} | {field} | {state}", column.header);
    }
    let missing = mapping.missing();
    if !missing.is_empty() {
        let _ = writeln!(text, "שדות חובה חסרים: {}", missing.join(", "));
    }
    text
}

fn date_range(batch: &ImportBatch) -> String {
    let dates: BTreeSet<NaiveDate> = batch
        .entries
        .iter()
        .map(|row| row.value.date)
        .chain(batch.documents.iter().map(|row| row.value.date))
        .chain(batch.receipts.iter().map(|row| row.value.date))
        .collect();
    match (dates.first(), dates.last()) {
        (Some(from), Some(to)) => format!("טווח תאריכים: {from} עד {to}\n"),
        _ => String::new(),
    }
}

/// Problems by kind and row. Messages of the book may quote a row, so only those of the reader
/// are said, without their values.
fn problems(issues: &[Issue]) -> String {
    let mut found = BTreeMap::<(&str, String), Vec<&str>>::new();
    for issue in issues.iter().filter(|i| i.severity != Severity::Warning) {
        let row = issue.key.strip_prefix("row ");
        let reason = match (row, issue.severity) {
            (Some(_), _) => {
                let said = issue.message.split(':').next().unwrap_or_default();
                said.chars()
                    .map(|c| if c.is_ascii_digit() { '#' } else { c })
                    .collect()
            }
            (None, Severity::Blocking) => "שורה לא תקינה".to_owned(),
            (None, Severity::Difference) => "שונה מהמקור".to_owned(),
            (None, _) => "כפולה".to_owned(),
        };
        let rows = found
            .entry((section_name(issue.section), reason))
            .or_default();
        rows.push(row.unwrap_or_default());
    }
    let mut text = String::new();
    for ((section, reason), rows) in found {
        let numbers: Vec<&str> = rows
            .iter()
            .copied()
            .filter(|row| !row.is_empty())
            .take(LISTED_ROWS)
            .collect();
        let at = match numbers.as_slice() {
            [] => String::new(),
            some => format!(" (שורות {})", some.join(", ")),
        };
        let _ = writeln!(text, "{section}: {reason}: {}{at}", rows.len());
    }
    text
}

pub(super) fn preview(
    args: PreviewArgs,
    db_path: &Path,
    book_number: Option<&str>,
) -> Result<(), CliError> {
    if args.into == Some(Target::New) {
        return Err(Refusal::TableIntoNew.into());
    }
    let years = args.years();
    if args.scope == Scope::Year && years.is_empty() {
        return Err(Refusal::ScopeNeedsYears.into());
    }
    let business: BusinessNumber = book_number
        .ok_or(Refusal::NoBook)?
        .parse()
        .map_err(StoreError::from)?;
    let sheet = read_sheet(&args.path)?;
    let db = BusinessDb::open(db_path)?;
    let book = db.open_book(&business)?;
    let chosen = choose(
        &sheet,
        &book,
        args.entity.as_deref(),
        args.template.as_deref(),
    )?;
    print!("{}", describe(&chosen, &sheet));

    let request = Request {
        path: fs::canonicalize(&args.path)?,
        into: Target::Current,
        business,
        years,
        scope: args.scope,
        table: Some(chosen.mapping.to_fields(&sheet)),
        name: None,
    };
    // Read the way `run` will read it.
    let reading = request.read(&db)?;
    let plan = book.preview_import(&reading.batch, &Mapping::default())?;
    let mut issues = reading.issues.clone();
    issues.extend(plan.issues.iter().cloned());

    println!("יעד: העסק הנוכחי {}", request.business);
    print!("{}", counts_text(&reading.batch, &plan));
    print!("{}", totals_text(&reading.batch));
    print!("{}", date_range(&reading.batch));
    print!("{}", validation_text(&issues));
    print!("{}", problems(&issues));
    if blocking(&issues) > 0 {
        let token = request.token(&plan.token)?;
        if let Some(table) = &reading.table {
            let path = db.book_path(&request.business)?;
            if let Some(file) = table.write_rejected(&path, &token, &plan, &issues)? {
                println!("השורות שנדחו נכתבו לקובץ: {}", file.display());
            }
        }
        return Err(Refusal::Blocked(blocking(&issues)).into());
    }
    save_plan(&request, &plan.token, db_path)
}

/// Applies `source=field`, where the source is a header or `#` and a column number.
fn assign(mapping: &mut ColumnMapping, set: &str) -> Result<(), Refusal> {
    let bad = || Refusal::BadSet(set.to_owned());
    let (source, code) = set.rsplit_once('=').ok_or_else(bad)?;
    let (source, code) = (source.trim(), code.trim());
    let columns = &mapping.columns;
    let at = match source.strip_prefix('#') {
        Some(number) => number
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&at| at < columns.len()),
        None => {
            let mut named = (0..columns.len()).filter(|&at| columns[at].header == source);
            named.next().filter(|_| named.next().is_none())
        }
    }
    .ok_or_else(|| Refusal::UnknownColumn(source.to_owned()))?;
    let field = match code {
        "-" => None,
        code => Some(Field::from_code(code).ok_or_else(|| {
            let known = Field::codes().collect::<Vec<_>>().join(", ");
            Refusal::UnknownField(code.to_owned(), known)
        })?),
    };
    mapping.set(at, field);
    Ok(())
}

pub(super) fn map(args: MapArgs, db_path: &Path, book: Option<&str>) -> Result<(), CliError> {
    let book = open_book(db_path, book)?;
    let sheet = read_sheet(&args.path)?;
    let signature = columns::signature(&sheet).ok_or(Refusal::NoHeaderTemplate)?;
    let mut chosen = choose(&sheet, &book, args.entity.as_deref(), None)?;
    for set in &args.set {
        assign(&mut chosen.mapping, set)?;
    }
    let name = args.save.trim();
    chosen.detection = None;
    chosen.template = Some(name.to_owned());
    book.save_import_template(name, &signature, &chosen.mapping.to_fields(&sheet))?;
    print!("{}", describe(&chosen, &sheet));
    println!("התבנית {name} נשמרה");
    Ok(())
}

pub(super) fn template(command: TemplateCommand, book: &BookDb) -> Result<(), CliError> {
    let kind = |mapping: &BTreeMap<String, String>| {
        let entity = mapping
            .get("entity")
            .and_then(|code| Entity::from_code(code));
        entity.map_or("?", Entity::label)
    };
    match command {
        TemplateCommand::List => {
            let templates = book.import_templates()?;
            if templates.is_empty() {
                println!("אין תבניות שמורות");
            }
            for template in templates {
                println!("{} | {}", template.name, kind(&template.mapping));
            }
        }
        TemplateCommand::Show { name } => {
            let template = find_template(book, &name)?;
            println!("{} | {}", template.name, kind(&template.mapping));
            if template.mapping.contains_key("reversed") {
                println!("כיוון חובה וזכות: הפוך");
            }
            println!("עמודה | שדה");
            for (key, code) in &template.mapping {
                let Some(column) = key.strip_prefix("column:") else {
                    continue;
                };
                // The number tells apart columns of the same name; the first needs none.
                println!("{} | {code}", column.strip_suffix("#1").unwrap_or(column));
            }
        }
    }
    Ok(())
}
