//! The `auden` command line, as a library so `auden-mcp` can run and describe it.

mod account;
mod ai;
mod allocation;
mod backup;
mod bank;
mod book;
mod budget;
mod business;
mod card_match;
mod cash;
mod cashbook;
mod check;
mod customer;
mod deposit;
mod doc;
mod doctype;
mod expense;
mod export;
mod fx;
mod import;
mod item;
mod journal;
mod opening;
mod period;
mod project;
mod purchase;
mod receipt;
mod report;
mod retainer;
mod role;
mod settings;
pub mod tools;
mod user;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{ArgAction, CommandFactory, Parser, Subcommand};
use journal::CliError;

const HELP_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nפקודות:\n{subcommands}\n\nאפשרויות:\n{options}";

/// Command line of the `auden` binary. Subcommands are added as features land.
#[derive(Parser)]
#[command(
    name = "auden",
    version,
    about = "אודן: הנהלת חשבונות לעסקים",
    help_template = HELP_TEMPLATE,
    override_usage = "auden [אפשרויות] <פקודה>",
    disable_help_flag = true,
    disable_help_subcommand = true,
    disable_version_flag = true,
    arg_required_else_help = true
)]
struct Cli {
    /// קובץ הנתונים
    #[arg(
        long,
        global = true,
        value_name = "קובץ",
        default_value_os_t = auden_store::default_registry(),
        hide_default_value = true
    )]
    db: PathBuf,
    /// מספר העסק שספרו נבחר
    #[arg(long, global = true, value_name = "מספר")]
    book: Option<String>,
    /// הצגת עזרה
    #[arg(short, long, global = true, action = ArgAction::Help)]
    help: Option<bool>,
    /// הצגת הגרסה
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// עוזר AI: הגדרות, מפתח ויומן שליחה
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden [--book <מספר עסק>] ai <פקודה>"
    )]
    Ai(ai::AiCommand),
    /// ניהול רשימת העוסקים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden business <פקודה>"
    )]
    Business(business::BusinessCommand),
    /// ספר החשבונות של עסק
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden book <פקודה>"
    )]
    Book(book::BookCommand),
    /// כרטיסי לקוחות וספקים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> customer <פקודה>"
    )]
    Customer(customer::CustomerCommand),
    /// כרטיסי פריטים וקבוצות פריטים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> item <פקודה>"
    )]
    Item(item::ItemCommand),
    /// פרויקטים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> project <פקודה>"
    )]
    Project(project::ProjectCommand),
    /// התאמת כרטיסים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card <פקודה>"
    )]
    Card(card_match::CardCommand),
    /// תרשים החשבונות
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> account <פקודה>"
    )]
    Account(account::AccountCommand),
    /// קליטת תקציב לחשבונות
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> budget <פקודה>"
    )]
    Budget(budget::BudgetCommand),
    /// פקודות יומן
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal <פקודה>"
    )]
    Journal(journal::JournalCommand),
    /// יתרות פתיחה וסגירת שנה
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> opening <פקודה>"
    )]
    Opening(opening::OpeningCommand),
    /// נעילת חודשים ופתיחתם מחדש
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> period <פקודה>"
    )]
    Period(period::PeriodCommand),
    /// דוחות: כרטסת, מאזן בוחן, רווח והפסד, מאזן, יתרות ומע"מ
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report <פקודה>"
    )]
    Report(report::ReportCommand),
    /// מט"ח: שערי חליפין וקודי מטבע
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx <פקודה>"
    )]
    Fx(fx::FxCommand),
    /// ספר תקבולים ותשלומים (חד צידית)
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cash <פקודה>"
    )]
    Cash(cash::CashCommand),
    /// ספר קופה: תנועות, איתור ותיקון
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cashbook <פקודה>"
    )]
    Cashbook(cashbook::CashbookCommand),
    /// צ'קים: תיקון תאריכי פרעון
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> check <פקודה>"
    )]
    Check(check::CheckCommand),
    /// מסמכי מכירה וחשבוניות
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc <פקודה>"
    )]
    Doc(doc::DocCommand),
    /// הגדרות סוגי המסמכים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doctype <פקודה>"
    )]
    Doctype(doctype::DocTypeCommand),
    /// חשבוניות הוצאה של ספקים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense <פקודה>"
    )]
    Expense(expense::ExpenseCommand),
    /// חשבונית עצמית
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> self-invoice <פקודה>"
    )]
    SelfInvoice(purchase::SelfInvoiceCommand),
    /// רשימון יבוא
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> import-decl <פקודה>"
    )]
    ImportDecl(purchase::ImportDeclCommand),
    /// חיוב תקופתי קבוע (ריטיינר) והפקתו
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> retainer <פקודה>"
    )]
    Retainer(retainer::RetainerCommand),
    /// קבלות וסגירת מסמכים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt <פקודה>"
    )]
    Receipt(receipt::ReceiptCommand),
    /// מספרי הקצאה (חשבוניות ישראל)
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation <פקודה>"
    )]
    Allocation(allocation::AllocationCommand),
    /// חשבונות בנק ודפי בנק
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank <פקודה>"
    )]
    Bank(bank::BankCommand),
    /// הפקדות לבנק
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit <פקודה>"
    )]
    Deposit(deposit::DepositCommand),
    /// הגדרות הספר: מע"מ, שנת מס ופרטי העסק להדפסה
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> settings <פקודה>"
    )]
    Settings(settings::SettingsCommand),
    /// משתמשים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> user <פקודה>"
    )]
    User(user::UserCommand),
    /// תפקידים והרשאות
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> role <פקודה>"
    )]
    Role(role::RoleCommand),
    /// גיבוי ושחזור
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden backup <פקודה>"
    )]
    Backup(backup::BackupCommand),
    /// תחזוקה: יצוא, יבוא, העברת נתונים, העברת שנה ושרות
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> maintenance <פקודה>"
    )]
    Maintenance(backup::MaintenanceCommand),
    /// יבוא נתונים מתוכנה אחרת: סריקה, תצוגה מקדימה, הרצה וביטול
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden [--book <מספר עסק>] import <פקודה>"
    )]
    Import(import::ImportCommand),
    /// יצוא דוחות לקובץ CSV
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export <דוח> --csv <קובץ>"
    )]
    Export(export::ExportCommand),
}

/// The command tree of the CLI, with global arguments propagated to every subcommand.
pub fn command() -> clap::Command {
    let mut command = Cli::command();
    command.build();
    command
}

/// Runs one CLI invocation; `args` starts with the program name.
pub fn run(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => return report_usage(err),
    };
    let result = match cli.command {
        Command::Ai(command) => ai::run(command, &cli.db, cli.book.as_deref()),
        Command::Import(command) => import::run(command, &cli.db, cli.book.as_deref()),
        Command::Business(command) => business::run(command, &cli.db).map_err(CliError::from),
        Command::Book(command) => match book::run(command, &cli.db, cli.book.as_deref()) {
            Some(result) => result.map_err(CliError::from),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Customer(command) => match cli.book.as_deref() {
            Some(number) => customer::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Item(command) => match cli.book.as_deref() {
            Some(number) => item::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Project(command) => match cli.book.as_deref() {
            Some(number) => project::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Card(command) => match cli.book.as_deref() {
            Some(number) => card_match::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Account(command) => match cli.book.as_deref() {
            Some(number) => account::run(command, &cli.db, number).map_err(CliError::from),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Budget(command) => match cli.book.as_deref() {
            Some(number) => budget::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Journal(command) => match cli.book.as_deref() {
            Some(number) => journal::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Opening(command) => match cli.book.as_deref() {
            Some(number) => opening::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Period(command) => match cli.book.as_deref() {
            Some(number) => period::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Report(command) => match cli.book.as_deref() {
            Some(number) => report::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Fx(command) => match cli.book.as_deref() {
            Some(number) => fx::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Cash(command) => match cli.book.as_deref() {
            Some(number) => cash::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Cashbook(command) => match cli.book.as_deref() {
            Some(number) => cashbook::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Check(command) => match cli.book.as_deref() {
            Some(number) => check::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Doc(command) => match cli.book.as_deref() {
            Some(number) => doc::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Doctype(command) => match cli.book.as_deref() {
            Some(number) => doctype::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Expense(command) => match cli.book.as_deref() {
            Some(number) => expense::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::SelfInvoice(command) => match cli.book.as_deref() {
            Some(number) => purchase::run_self_invoice(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::ImportDecl(command) => match cli.book.as_deref() {
            Some(number) => purchase::run_import_decl(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Retainer(command) => match cli.book.as_deref() {
            Some(number) => retainer::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Receipt(command) => match cli.book.as_deref() {
            Some(number) => receipt::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Allocation(command) => match cli.book.as_deref() {
            Some(number) => allocation::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Bank(command) => match cli.book.as_deref() {
            Some(number) => bank::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Deposit(command) => match cli.book.as_deref() {
            Some(number) => deposit::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Settings(command) => match cli.book.as_deref() {
            Some(number) => settings::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::User(command) => match cli.book.as_deref() {
            Some(number) => user::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Role(command) => match cli.book.as_deref() {
            Some(number) => role::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Backup(command) => match backup::run(command, &cli.db, cli.book.as_deref()) {
            Some(result) => result,
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Maintenance(command) => match cli.book.as_deref() {
            Some(number) => backup::maintain(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
        Command::Export(command) => match cli.book.as_deref() {
            Some(number) => export::run(command, &cli.db, number),
            None => return report_usage(clap::Error::new(ErrorKind::MissingRequiredArgument)),
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("שגיאה: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Clap words its errors in English, so only its help and version output is passed through.
fn report_usage(err: clap::Error) -> ExitCode {
    let message = match err.kind() {
        ErrorKind::DisplayHelp
        | ErrorKind::DisplayVersion
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => err.exit(),
        ErrorKind::MissingRequiredArgument => "חסר שדה חובה",
        ErrorKind::MissingSubcommand => "חסרה פקודה",
        ErrorKind::InvalidSubcommand => "פקודה לא מוכרת",
        ErrorKind::UnknownArgument => "אפשרות לא מוכרת",
        _ => "ערך לא תקין",
    };
    eprintln!("שגיאה: {message}. לעזרה: auden --help");
    ExitCode::from(2)
}
