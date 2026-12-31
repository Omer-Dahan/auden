//! The `auden bank` subcommands. They work on the book selected with `--book`.

use std::path::{Path, PathBuf};

use auden_core::bank::{StatementEntry, parse_signed};
use auden_core::bank_recon::DEFAULT_WINDOW_DAYS;
use auden_core::journal::parse_date;
use auden_core::money::format_agorot;
use auden_import::statement::{self, StatementError};
use auden_store::{BusinessDb, StoreError};
use clap::{Args, Subcommand};

use crate::deposit::parse_bank_account;
use crate::doc::user;
use crate::import::Refusal;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum BankCommand {
    /// הוספת חשבון בנק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank add --account <בנק|סניף|מספר> \
                          --ledger <קוד חשבון> [--nickname <כינוי>]"
    )]
    Add {
        /// בנק|סניף|מספר חשבון
        #[arg(long, value_name = "חשבון בנק")]
        account: String,
        /// חשבון הנהלת החשבונות של הבנק
        #[arg(long, value_name = "קוד חשבון")]
        ledger: u32,
        /// כינוי
        #[arg(
            long,
            value_name = "כינוי",
            default_value = "",
            hide_default_value = true
        )]
        nickname: String,
    },
    /// רשימת חשבונות הבנק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank list"
    )]
    List,
    /// הוספת שורה לדף בנק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank row <בנק|סניף|מספר> --date <תאריך> \
                          --amount <סכום> [--ref <אסמכתא>] [--description <תיאור>]"
    )]
    Row(RowArgs),
    /// קליטת דף בנק מקובץ xls, xlsx או טקסט מופרד
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank import <בנק|סניף|מספר> --file <קובץ> \
                          [--preview]"
    )]
    Import {
        /// בנק|סניף|מספר חשבון
        #[arg(value_name = "חשבון בנק")]
        account: String,
        /// קובץ עם העמודות תאריך, סכום (עם סימן) או חובה וזכות, אסמכתא, תיאור
        #[arg(long, value_name = "קובץ", alias = "csv")]
        file: PathBuf,
        /// הצגת מה שייקלט, בלי לשמור
        #[arg(long)]
        preview: bool,
    },
    /// ביטול קליטה של דף בנק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank undo <מספר קליטה>"
    )]
    Undo {
        /// מספר הקליטה
        #[arg(value_name = "מספר קליטה")]
        intake: i64,
    },
    /// דף בנק לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank page <בנק|סניף|מספר> --from <תאריך> \
                          --to <תאריך>"
    )]
    Page {
        /// בנק|סניף|מספר חשבון
        #[arg(value_name = "חשבון בנק")]
        account: String,
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// התאמת תנועה בספרים לשורת דף בנק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank match --account <בנק|סניף|מספר> \
                          --book-line <מזהה> --statement-line <מזהה> [--days <ימים>]"
    )]
    Match {
        /// בנק|סניף|מספר חשבון
        #[arg(long, value_name = "חשבון בנק")]
        account: String,
        /// תנועה בספרים, כמו שהיא מופיעה בדוח bank-recon
        #[arg(long, value_name = "מזהה")]
        book_line: String,
        /// מזהה שורת דף הבנק
        #[arg(long, value_name = "מזהה")]
        statement_line: i64,
        /// הפרש הימים המרבי בין התאריכים (ברירת מחדל: 3)
        #[arg(long, value_name = "ימים", default_value_t = DEFAULT_WINDOW_DAYS, hide_default_value = true)]
        days: u32,
    },
    /// ביטול התאמה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> bank unmatch <מספר התאמה> [--reason <סיבה>]"
    )]
    Unmatch {
        /// מספר ההתאמה
        #[arg(value_name = "מספר התאמה")]
        id: i64,
        /// סיבה, חובה בתקופה סגורה
        #[arg(
            long,
            value_name = "סיבה",
            default_value = "",
            hide_default_value = true
        )]
        reason: String,
    },
}

#[derive(Args)]
pub struct RowArgs {
    /// בנק|סניף|מספר חשבון
    #[arg(value_name = "חשבון בנק")]
    account: String,
    /// תאריך ערך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// סכום בשקלים: חיובי לזכות, שלילי לחובה
    #[arg(long, value_name = "סכום", allow_hyphen_values = true)]
    amount: String,
    /// אסמכתא
    #[arg(
        long = "ref",
        value_name = "אסמכתא",
        default_value = "",
        hide_default_value = true
    )]
    reference: String,
    /// תיאור
    #[arg(
        long,
        value_name = "תיאור",
        default_value = "",
        hide_default_value = true
    )]
    description: String,
}

pub fn run(command: BankCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        BankCommand::Add {
            account,
            ledger,
            nickname,
        } => {
            book.open_bank_account(parse_bank_account(&account)?, ledger, &nickname)?;
            println!("חשבון הבנק נוסף");
        }
        BankCommand::List => {
            let accounts = book.list_bank_accounts()?;
            if accounts.is_empty() {
                println!("לא נמצאו חשבונות בנק");
                return Ok(());
            }
            println!("בנק | שם הבנק | סניף | מספר חשבון | כינוי | חשבון בספרים | פעיל");
            for card in &accounts {
                println!(
                    "{} | {} | {} | {} | {} | {} | {}",
                    card.account.bank,
                    card.bank_name,
                    card.account.branch,
                    card.account.number,
                    card.nickname,
                    card.ledger,
                    if card.active { "כן" } else { "לא" },
                );
            }
            for card in accounts.iter().filter(|card| card.shared_ledger) {
                println!(
                    "אזהרה: כרטיס {} משויך ליותר מחשבון בנק אחד, ולכן יתרת הספרים משותפת",
                    card.ledger
                );
            }
        }
        BankCommand::Row(args) => {
            let entry = StatementEntry {
                value_date: parse_date(&args.date)?,
                amount: parse_signed(&args.amount)?,
                reference: args.reference,
                description: args.description,
            };
            book.add_statement_row(parse_bank_account(&args.account)?, &entry)?;
            println!("השורה נקלטה");
        }
        BankCommand::Import {
            account,
            file,
            preview,
        } => {
            let account = parse_bank_account(&account)?;
            let lines = statement::read(&file).map_err(|error| match error {
                StatementError::Table(error) => CliError::from(Refusal::from(error)),
                StatementError::Columns(error) => StoreError::from(error).into(),
            })?;
            let report = if preview {
                book.preview_statement_lines(account, lines)?
            } else {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                book.import_statement_lines(account, &name, lines, &user())?
            };
            let verb = if preview {
                "ייקלטו"
            } else {
                "נקלטו"
            };
            println!(
                "שורות בקובץ: {}, {verb}: {}, כבר קיימות: {}, נדחו: {}",
                report.total,
                report.inserted,
                report.existing,
                report.rejected.len(),
            );
            if preview && !report.added.is_empty() {
                println!("תאריך ערך | סכום | אסמכתא | תיאור");
                for entry in &report.added {
                    println!(
                        "{} | {} | {} | {}",
                        entry.value_date,
                        format_agorot(entry.amount),
                        entry.reference,
                        entry.description,
                    );
                }
            }
            for rejected in report.rejected {
                println!("שורה {}: {}", rejected.line, rejected.reason);
            }
            if preview {
                println!("תצוגה מקדימה בלבד, דבר לא נשמר");
            } else if let Some(intake) = report.intake {
                println!("קליטה מספר {intake}. לביטול: bank undo {intake}");
            }
        }
        BankCommand::Undo { intake } => {
            let removed = book.undo_bank_intake(intake)?;
            println!("קליטה מספר {intake} בוטלה, הוסרו {removed} שורות");
        }
        BankCommand::Page { account, from, to } => {
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let rows = book.bank_page(parse_bank_account(&account)?, from, to)?;
            println!("דף בנק {account} לתקופה {from} עד {to}");
            if rows.is_empty() {
                println!("לא נמצאו שורות");
                return Ok(());
            }
            println!("מזהה | תאריך ערך | חובה | זכות | אסמכתא | תיאור | הותאם");
            for row in rows {
                println!(
                    "{} | {} | {} | {} | {} | {} | {}",
                    row.id,
                    row.value_date,
                    format_agorot(row.debit),
                    format_agorot(row.credit),
                    row.reference,
                    row.description,
                    if row.matched { "כן" } else { "לא" },
                );
            }
        }
        BankCommand::Match {
            account,
            book_line,
            statement_line,
            days,
        } => {
            let id = book.match_bank_line(
                parse_bank_account(&account)?,
                book_line.parse().map_err(StoreError::from)?,
                statement_line,
                days,
                &user(),
            )?;
            println!("התאמה מספר {id} נרשמה");
        }
        BankCommand::Unmatch { id, reason } => {
            book.unmatch_bank_line(id, &user(), &reason)?;
            println!("התאמה מספר {id} בוטלה");
        }
    }
    Ok(())
}
