//! The `auden import` subcommands. `preview` records a plan next to the registry and `run`
//! writes only what that plan described. Scan and preview never print customer rows.
//! Directories are uniform exports; single files are tables, handled with [`tables`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::import::{Digest, ImportBatch, Issue, Mapping, Section, Severity};
use auden_import::columns::MappingError;
use auden_import::heshbon::HeshbonError;
use auden_import::sa12::Sa12Error;
use auden_import::table::TableError;
use auden_import::uniform::{self, Summary, UniformError};
use auden_store::{
    BookDb, BusinessDb, Plan, RunRecord, StoreError, counts_text, create_data_dirs,
    create_data_file, report_text, section_name, totals_text, validation_text,
};
use chrono::{Datelike, NaiveDate};
use clap::{Args, Subcommand, ValueEnum};

use crate::journal::CliError;
use legacy::Kind;
use tables::{TableRun, TemplateCommand};

mod heshbon;
mod legacy;
mod tables;

const TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";
const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const PLAN_DIR: &str = "import-plans";

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error(transparent)]
    Source(#[from] UniformError),
    #[error("אין תוכנית ייבוא כזו. יש להריץ import preview ולהעתיק את מספר התוכנית")]
    UnknownPlan,
    #[error("התוכנית אינה עדכנית: הקובץ או הספר השתנו. יש להריץ שוב import preview")]
    StalePlan,
    #[error("יש {0} בעיות חוסמות, ולכן אין תוכנית לייבוא ודבר לא נשמר")]
    Blocked(usize),
    #[error("יבוא לעסק הנוכחי דורש את מספר העסק: auden --book <מספר> import preview")]
    NoBook,
    #[error("מספר העוסק בקובץ ({file}) אינו מספר העסק שנבחר ({book})")]
    OtherBusiness { file: String, book: String },
    #[error("העסק {0} כבר קיים. יש להשתמש ב---into current")]
    BusinessExists(String),
    #[error("בקובץ אין נתונים לשנים שנבחרו. שנת הקובץ: {0}")]
    NoSuchYear(i32),
    #[error("נתיב המקור אינו נתמך")]
    BadPath,
    #[error(
        "הקובץ אינו מקור נתמך לסריקה: נדרשת תיקיית מבנה אחיד או קובץ מסד נתונים של SQL Anywhere"
    )]
    UnknownSource,
    #[error("זהו מסד נתונים של SQL Server, וקריאה שלו אינה נתמכת")]
    SqlServer,
    #[error(transparent)]
    Legacy(#[from] Sa12Error),
    #[error("מקובץ זה אפשר לייבא רק לעסק חדש (--into new). יבוא לעסק הנוכחי אינו נתמך בשלב זה")]
    LegacyIntoCurrent,
    #[error("בקובץ אין נתונים לשנים שנבחרו. שנות הקובץ: {0}")]
    NoSuchYears(String),
    #[error(transparent)]
    Table(#[from] TableError),
    #[error(transparent)]
    Mapping(#[from] MappingError),
    #[error("האפשרויות --entity ו---template מתאימות לקובץ טבלה בלבד")]
    NotTable,
    #[error("קובץ טבלה מיובא רק לעסק הנוכחי (--into current)")]
    TableIntoNew,
    #[error("בקובץ טבלה יש לציין שנים עם --years כדי להשתמש ב---scope year")]
    ScopeNeedsYears,
    #[error("אין תבנית בשם {0}")]
    UnknownTemplate(String),
    #[error("{0} אינם מיובאים בפקודה זו, ולכן אין תוכנית ודבר לא נשמר")]
    NotImportable(&'static str),
    #[error("השיוך {0} אינו תקין. הצורה היא עמודה=שדה, או עמודה=- לביטול שיוך")]
    BadSet(String),
    #[error("אין עמודה בשם {0}, או שיש כמה כאלה. אפשר לציין מספר עמודה: #3")]
    UnknownColumn(String),
    #[error("אין שדה יעד בשם {0}. השדות: {1}")]
    UnknownField(String, String),
    #[error("בקובץ אין שורת כותרות, ולכן אי אפשר לשמור לו תבנית")]
    NoHeaderTemplate,
    #[error(transparent)]
    Heshbon(#[from] HeshbonError),
    #[error("מתיקיית חשבשבת אפשר לייבא רק לעסק חדש (--into new)")]
    HeshbonIntoCurrent,
    #[error("בתיקיית חשבשבת יש לציין את מספר העסק ואת שמו: --number ו---name")]
    HeshbonBusiness,
    #[error("האפשרויות --number ו---name מתאימות לתיקיית חשבשבת בלבד")]
    NotHeshbon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Target {
    New,
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    /// Cards, accounts, items and opening balances.
    Opening,
    /// The same, with the movements and documents of the export's tax year.
    Year,
    /// Everything in the source.
    Full,
}

#[derive(Subcommand)]
pub enum ImportCommand {
    /// סריקת מקור: מבנה, עסק, שנים ומספר רשומות
    #[command(help_template = TEMPLATE, override_usage = "auden import scan <מקור>")]
    Scan {
        /// תיקיית קובצי המבנה האחיד, תיקיית ייצוא של חשבשבת, או קובץ מסד נתונים של SQL Anywhere
        #[arg(value_name = "מקור")]
        path: PathBuf,
    },
    /// בדיקת הייבוא בלי לכתוב לספר, ומתן מספר תוכנית
    #[command(
        help_template = TEMPLATE,
        override_usage = "auden [--book <מספר עסק>] import preview <מקור> [אפשרויות]"
    )]
    Preview(PreviewArgs),
    /// שיוך עמודות של קובץ טבלה ושמירתו כתבנית
    #[command(
        help_template = TEMPLATE,
        override_usage = "auden --book <מספר עסק> import map <קובץ> [אפשרויות] --save <שם>"
    )]
    Map(tables::MapArgs),
    /// תבניות השיוך השמורות
    #[command(
        subcommand,
        help_template = "{about}\n\nשימוש: {usage}\n\nפקודות:\n{subcommands}\n\nאפשרויות:\n{options}",
        override_usage = "auden --book <מספר עסק> import template <פקודה>"
    )]
    Template(TemplateCommand),
    /// ביצוע תוכנית שהתקבלה מ-preview
    #[command(help_template = TEMPLATE, override_usage = "auden import run <תוכנית>")]
    Run {
        /// מספר התוכנית
        #[arg(value_name = "תוכנית")]
        plan: String,
    },
    /// ריצות הייבוא של העסק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> import list"
    )]
    List,
    /// הדוח של ריצת ייבוא
    #[command(
        help_template = TEMPLATE,
        override_usage = "auden --book <מספר עסק> import show <ריצה>"
    )]
    Show {
        /// מספר הריצה
        #[arg(value_name = "ריצה")]
        run: i64,
    },
    /// ביטול ריצת ייבוא
    #[command(
        help_template = TEMPLATE,
        override_usage = "auden --book <מספר עסק> import undo <ריצה>"
    )]
    Undo {
        /// מספר הריצה
        #[arg(value_name = "ריצה")]
        run: i64,
    },
}

#[derive(Args)]
pub struct PreviewArgs {
    /// תיקיית מבנה אחיד או ייצוא חשבשבת, קובץ SQL Anywhere, או קובץ xls, xlsx או טקסט מופרד
    #[arg(value_name = "מקור")]
    path: PathBuf,
    /// סוג הנתונים בקובץ טבלה, במקום הזיהוי האוטומטי
    #[arg(long, value_name = "סוג", value_parser = tables::entity_codes())]
    entity: Option<String>,
    /// שם תבנית שיוך שמורה לקובץ טבלה
    #[arg(long, value_name = "שם", conflicts_with = "entity")]
    template: Option<String>,
    /// יעד: new (עסק חדש לפי הקובץ) או current (העסק שנבחר)
    #[arg(long, value_name = "יעד")]
    into: Option<Target>,
    /// שנים לייבוא, מופרדות בפסיק, ואפשר טווח: 2019-2023
    #[arg(long, value_name = "שנים", value_delimiter = ',', value_parser = year_span)]
    years: Vec<YearSpan>,
    /// היקף: opening, year או full
    #[arg(
        long,
        value_name = "היקף",
        default_value = "full",
        hide_default_value = true
    )]
    scope: Scope,
    /// מספר העסק החדש, לתיקיית חשבשבת
    #[arg(long, value_name = "מספר")]
    number: Option<String>,
    /// שם העסק החדש, לתיקיית חשבשבת
    #[arg(long, value_name = "שם")]
    name: Option<String>,
}

/// One year, or a range of them.
#[derive(Debug, Clone)]
pub struct YearSpan(i32, i32);

fn year_span(text: &str) -> Result<YearSpan, String> {
    let (from, to) = text.split_once('-').unwrap_or((text, text));
    match (from.trim().parse(), to.trim().parse()) {
        (Ok(from), Ok(to)) if from <= to && (1900..=2200).contains(&from) && to <= 2200 => {
            Ok(YearSpan(from, to))
        }
        _ => Err("שנה או טווח שנים, למשל 2023 או 2019-2023".to_owned()),
    }
}

impl PreviewArgs {
    fn years(&self) -> Vec<i32> {
        let spans = self.years.iter().flat_map(|span| span.0..=span.1);
        spans.collect::<BTreeSet<_>>().into_iter().collect()
    }
}

/// What `preview` was asked, which `run` has to repeat exactly.
struct Request {
    path: PathBuf,
    into: Target,
    /// The business that is written to.
    business: BusinessNumber,
    years: Vec<i32>,
    scope: Scope,
    /// The column mapping of a table file, as templates save it.
    table: Option<BTreeMap<String, String>>,
    /// The name of the new business, for a source that does not hold it.
    name: Option<String>,
}

/// A source read according to a request.
struct Loaded {
    batch: ImportBatch,
    issues: Vec<Issue>,
    /// The year the balance check falls back on.
    year: i32,
    table: Option<TableRun>,
}

impl Request {
    fn encode(&self) -> Result<String, Refusal> {
        let path = self
            .path
            .to_str()
            .filter(|path| !path.contains('\n'))
            .ok_or(Refusal::BadPath)?;
        let into = self.into.to_possible_value().ok_or(Refusal::UnknownPlan)?;
        let scope = self.scope.to_possible_value().ok_or(Refusal::UnknownPlan)?;
        let years: Vec<_> = self.years.iter().map(i32::to_string).collect();
        let mut text = format!(
            "{}\n{}\n{}\n{}\n{path}\n",
            into.get_name(),
            self.business,
            scope.get_name(),
            years.join(",")
        );
        for (key, value) in self.table.iter().flatten() {
            let _ = writeln!(text, "{key}\t{value}");
        }
        // Under the empty key, which no column has.
        if let Some(name) = &self.name {
            let _ = writeln!(text, "\t{name}");
        }
        Ok(text)
    }

    fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let into = Target::from_str(lines.next()?, false).ok()?;
        let business = lines.next()?.parse().ok()?;
        let scope = Scope::from_str(lines.next()?, false).ok()?;
        let years = lines
            .next()?
            .split(',')
            .filter(|year| !year.is_empty())
            .map(|year| year.parse().ok())
            .collect::<Option<_>>()?;
        let path = lines.next()?.into();
        let mut table: BTreeMap<_, _> = lines
            .map(|line| line.split_once('\t'))
            .map(|pair| pair.map(|(key, value)| (key.to_owned(), value.to_owned())))
            .collect::<Option<_>>()?;
        let name = table.remove("");
        Some(Self {
            path,
            into,
            business,
            years,
            scope,
            table: (!table.is_empty()).then_some(table),
            name,
        })
    }

    /// The plan number. `basis` is what the target looked like when it was previewed.
    fn token(&self, basis: &str) -> Result<String, Refusal> {
        let mut digest = Digest::default();
        digest.add(&self.encode()?);
        digest.add(basis);
        Ok(digest.hex())
    }

    /// Drops what the years and the scope leave out.
    fn keep_asked(&self, loaded: &mut Loaded) {
        let years = match (self.years.is_empty(), self.scope) {
            (false, _) => self.years.clone(),
            (true, Scope::Year) => vec![loaded.year],
            (true, _) => Vec::new(),
        };
        let kept = |date: NaiveDate| years.is_empty() || years.contains(&date.year());
        let batch = &mut loaded.batch;
        batch.entries.retain(|row| kept(row.value.date));
        batch.documents.retain(|row| kept(row.value.date));
        batch.receipts.retain(|row| kept(row.value.date));
        if self.scope == Scope::Opening {
            batch.entries.clear();
            batch.documents.clear();
            batch.receipts.clear();
        }
    }

    /// Reads the source and keeps what the years and the scope ask for.
    fn read(&self, db: &BusinessDb) -> Result<Loaded, CliError> {
        let mut loaded = match &self.table {
            Some(saved) => tables::load(self, saved, &db.open_book(&self.business)?)?,
            None => {
                let reading = uniform::read(&self.path).map_err(Refusal::from)?;
                let year = reading.summary.year;
                if !self.years.is_empty() && !self.years.contains(&year) {
                    return Err(Refusal::NoSuchYear(year).into());
                }
                Loaded {
                    batch: reading.batch,
                    issues: reading.issues,
                    year,
                    table: None,
                }
            }
        };
        self.keep_asked(&mut loaded);
        Ok(loaded)
    }
}

pub fn run(command: ImportCommand, db_path: &Path, book: Option<&str>) -> Result<(), CliError> {
    match command {
        ImportCommand::Scan { path } => scan(&path),
        ImportCommand::Preview(args) if heshbon::is_export(&args.path) => {
            heshbon::preview(args, db_path)
        }
        ImportCommand::Preview(args) if args.number.is_some() || args.name.is_some() => {
            Err(Refusal::NotHeshbon.into())
        }
        ImportCommand::Preview(args) if args.path.is_dir() => preview(args, db_path, book),
        ImportCommand::Preview(args) => match legacy::kind(&args.path) {
            Kind::Legacy => legacy::preview(args, db_path),
            Kind::SqlServer => Err(Refusal::SqlServer.into()),
            Kind::Other => tables::preview(args, db_path, book),
        },
        ImportCommand::Map(args) => tables::map(args, db_path, book),
        ImportCommand::Template(command) => tables::template(command, &open_book(db_path, book)?),
        ImportCommand::Run { plan } => execute(&plan, db_path),
        ImportCommand::List => {
            let runs = open_book(db_path, book)?.import_runs()?;
            if runs.is_empty() {
                println!("אין ריצות ייבוא");
            }
            for run in runs {
                println!("{}", run_line(&run));
            }
            Ok(())
        }
        ImportCommand::Show { run } => {
            let (record, report) = open_book(db_path, book)?.import_report(run)?;
            println!("{}", run_line(&record));
            match report {
                Some(report) => print!("{report}"),
                None => println!("לריצה זו לא נשמר דוח"),
            }
            Ok(())
        }
        ImportCommand::Undo { run } => undo(run, db_path, book),
    }
}

fn undo(run: i64, db_path: &Path, book: Option<&str>) -> Result<(), CliError> {
    let open = open_book(db_path, book)?;
    let system = open.import_report(run)?.0.system;
    open.undo_import(run)?;
    println!("ריצת ייבוא {run} בוטלה");
    drop(open);
    // A legacy or a חשבשבת run always creates its business, so taking the run back takes
    // that too.
    if (legacy::is_legacy_system(&system) || heshbon::is_heshbon_system(&system))
        && let Some(number) = book
    {
        let number = number.parse().map_err(StoreError::from)?;
        if BusinessDb::open(db_path)?.remove_imported_business(&number)? {
            println!("העסק {number} שנוצר בייבוא הוסר");
        }
    }
    Ok(())
}

fn open_book(db_path: &Path, book: Option<&str>) -> Result<BookDb, CliError> {
    let number = book
        .ok_or(Refusal::NoBook)?
        .parse()
        .map_err(StoreError::from)?;
    Ok(BusinessDb::open(db_path)?.open_book(&number)?)
}

fn run_line(run: &RunRecord) -> String {
    let status = match &run.undone_at {
        Some(at) => format!("בוטלה ב-{at}"),
        None => format!("נוספו {}", run.added),
    };
    format!("{} | {} | {} | {status}", run.id, run.at, run.system)
}

fn scan(path: &Path) -> Result<(), CliError> {
    if path.is_file() {
        return match legacy::kind(path) {
            Kind::Legacy => legacy::scan(path),
            Kind::SqlServer => Err(Refusal::SqlServer.into()),
            Kind::Other => Err(Refusal::UnknownSource.into()),
        };
    }
    if heshbon::is_export(path) {
        return heshbon::scan(path);
    }
    let reading = uniform::read(path).map_err(Refusal::from)?;
    let summary = &reading.summary;
    println!("מבנה: מבנה אחיד 1.31");
    println!("עסק: {} | {}", summary.vat_number, summary.business_name);
    println!("שנים: {}", summary.year);
    println!("רשומות:");
    for (code, count) in &summary.records {
        println!("{code}: {count}");
    }
    Ok(())
}

/// A new business as the export describes it.
fn new_business(summary: &Summary) -> Result<Business, CliError> {
    let kind = if summary.vat_number.starts_with('5') {
        BusinessType::Company
    } else {
        BusinessType::Licensed
    };
    let number = BusinessNumber::parse(&summary.vat_number, kind).map_err(StoreError::from)?;
    let name = match summary.business_name.as_str() {
        "" => summary.vat_number.clone(),
        name => name.to_owned(),
    };
    Ok(Business {
        number,
        name,
        kind,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: u16::try_from(summary.year).ok(),
        active: true,
        vat_status: kind.default_vat_status(),
    })
}

/// What a run into an empty new book would do, tried out in a folder that is thrown away.
fn preview_new(summary: &Summary, batch: &ImportBatch) -> Result<Plan, CliError> {
    let scratch = tempfile::tempdir()?;
    let db = BusinessDb::open(scratch.path().join("auden.db"))?;
    let business = new_business(summary)?;
    db.add_business(&business)?;
    let book = db.open_book(&business.number)?;
    Ok(book.preview_import(batch, &Mapping::default())?)
}

fn require_absent(db: &BusinessDb, number: &BusinessNumber) -> Result<(), CliError> {
    if db.list_businesses()?.iter().any(|b| b.number == *number) {
        return Err(Refusal::BusinessExists(number.to_string()).into());
    }
    Ok(())
}

fn blocking(issues: &[Issue]) -> usize {
    issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocking)
        .count()
}

fn preview(args: PreviewArgs, db_path: &Path, book: Option<&str>) -> Result<(), CliError> {
    if args.entity.is_some() || args.template.is_some() {
        return Err(Refusal::NotTable.into());
    }
    let source = uniform::read(&args.path).map_err(Refusal::from)?.summary;
    let into = args.into.unwrap_or(Target::Current);
    let business = match into {
        Target::New => new_business(&source)?.number,
        Target::Current => {
            let number: BusinessNumber = book
                .ok_or(Refusal::NoBook)?
                .parse()
                .map_err(StoreError::from)?;
            if number.as_str() != source.vat_number {
                return Err(Refusal::OtherBusiness {
                    file: source.vat_number,
                    book: number.to_string(),
                }
                .into());
            }
            number
        }
    };
    let request = Request {
        path: fs::canonicalize(&args.path)?,
        into,
        business,
        years: args.years(),
        scope: args.scope,
        table: None,
        name: None,
    };
    let db = BusinessDb::open(db_path)?;
    let reading = request.read(&db)?;
    let (plan, basis) = match request.into {
        Target::New => {
            require_absent(&db, &request.business)?;
            let plan = preview_new(&source, &reading.batch)?;
            (plan, format!("{:?}", reading.batch))
        }
        Target::Current => {
            let book = db.open_book(&request.business)?;
            let plan = book.preview_import(&reading.batch, &Mapping::default())?;
            let basis = plan.token.clone();
            (plan, basis)
        }
    };
    let mut issues = reading.issues.clone();
    issues.extend(plan.issues.iter().cloned());

    println!("מקור: {}", reading.batch.source.system);
    println!("טביעת אצבע: {}", reading.batch.source.fingerprint);
    let target = match request.into {
        Target::New => "עסק חדש",
        Target::Current => "העסק הנוכחי",
    };
    println!("יעד: {target} {}", request.business);
    print!("{}", counts_text(&reading.batch, &plan));
    print!("{}", totals_text(&reading.batch));
    print!("{}", validation_text(&issues));
    for issue in issues.iter().filter(|i| i.severity != Severity::Warning) {
        // Messages about cards name them, so only the kind of problem is said here.
        let reason = match issue.section {
            Section::Customer | Section::CustomerAccount => "כרטיס דומה או לא תקין",
            _ => &issue.message,
        };
        println!("{}: {reason}", section_name(issue.section));
    }
    if blocking(&issues) > 0 {
        return Err(Refusal::Blocked(blocking(&issues)).into());
    }

    save_plan(&request, &basis, db_path)
}

fn save_plan(request: &Request, basis: &str, db_path: &Path) -> Result<(), CliError> {
    let token = write_plan(request, basis, db_path)?;
    println!("תוכנית: {token}");
    println!("לביצוע: auden import run {token}");
    Ok(())
}

/// Keeps the request under its plan number, which is returned.
fn write_plan(request: &Request, basis: &str, db_path: &Path) -> Result<String, CliError> {
    let token = request.token(basis)?;
    let folder = plan_folder(db_path);
    create_data_dirs(&folder)?;
    let file = folder.join(&token);
    create_data_file(&file)?;
    fs::write(&file, request.encode()?)?;
    Ok(token)
}

fn plan_folder(db_path: &Path) -> PathBuf {
    db_path.parent().unwrap_or(Path::new("")).join(PLAN_DIR)
}

fn execute(token: &str, db_path: &Path) -> Result<(), CliError> {
    // The token names a file, so nothing but the digits of a digest is accepted.
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Refusal::UnknownPlan.into());
    }
    let file = plan_folder(db_path).join(token);
    let text = fs::read_to_string(&file).map_err(|_| Refusal::UnknownPlan)?;
    let request = Request::decode(&text).ok_or(Refusal::UnknownPlan)?;
    if heshbon::is_export(&request.path) {
        heshbon::execute(&request, token, db_path)?;
        fs::remove_file(&file)?;
        return Ok(());
    }
    if request.table.is_none() && legacy::is_legacy(&request.path) {
        legacy::execute(&request, token, db_path)?;
        fs::remove_file(&file)?;
        return Ok(());
    }
    let db = BusinessDb::open(db_path)?;
    let reading = request.read(&db)?;
    // Only a uniform export describes a business that can be created.
    let summary = match request.into {
        Target::New => Some(uniform::read(&request.path).map_err(Refusal::from)?.summary),
        Target::Current => None,
    };
    let batch = &reading.batch;
    if blocking(&reading.issues) > 0 {
        return Err(Refusal::Blocked(blocking(&reading.issues)).into());
    }
    let mapping = Mapping::default();
    let (book, store_token) = match request.into {
        Target::New => {
            let summary = summary.as_ref().ok_or(Refusal::UnknownPlan)?;
            require_absent(&db, &request.business)?;
            if request.token(&format!("{batch:?}"))? != token {
                return Err(Refusal::StalePlan.into());
            }
            // Tried out first, so that a refused import leaves no empty business behind.
            let trial = preview_new(summary, batch)?;
            if blocking(&trial.issues) > 0 {
                return Err(Refusal::Blocked(blocking(&trial.issues)).into());
            }
            db.add_business(&new_business(summary)?)?;
            let book = db.open_book(&request.business)?;
            let store_token = book.preview_import(batch, &mapping)?.token;
            (book, store_token)
        }
        Target::Current => {
            let book = db.open_book(&request.business)?;
            let store_token = book.preview_import(batch, &mapping)?.token;
            if request.token(&store_token)? != token {
                return Err(Refusal::StalePlan.into());
            }
            (book, store_token)
        }
    };
    let done = book.run_import(batch, &mapping, &store_token)?;

    let mut issues = reading.issues.clone();
    issues.extend(done.plan.issues.iter().cloned());
    // A table of cards or documents holds no balances to compare.
    let balances =
        if reading.table.is_none() || !batch.entries.is_empty() || !batch.openings.is_empty() {
            Some(book.import_balances(batch, reading.year)?)
        } else {
            None
        };
    let mut report = report_text(batch, &done.plan, &issues, balances.as_deref());
    if let Some(table) = &reading.table {
        let path = db.book_path(&request.business)?;
        if let Some(file) = table.write_rejected(&path, token, &done.plan, &issues)? {
            let _ = writeln!(report, "השורות שנדחו נכתבו לקובץ: {}", file.display());
        }
    }
    book.save_import_report(done.id, &report)?;
    fs::remove_file(&file)?;
    println!("ריצת ייבוא {} הושלמה בעסק {}", done.id, request.business);
    print!("{report}");
    Ok(())
}
