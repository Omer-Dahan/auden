//! The `auden period` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_store::{BusinessDb, StoreError};
use chrono::NaiveDate;
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum PeriodCommand {
    /// נעילת חודש לכל סוגי הרישום
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> period close <YYYY-MM>"
    )]
    Close {
        /// החודש לסגירה
        #[arg(value_name = "חודש", value_parser = month)]
        month: NaiveDate,
    },
    /// פתיחה מחדש של חודש סגור, נרשמת ביומן הביקורת
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> period reopen <YYYY-MM> --reason <סיבה> --user <משתמש>"
    )]
    Reopen {
        /// החודש לפתיחה
        #[arg(value_name = "חודש", value_parser = month)]
        month: NaiveDate,
        /// סיבת הפתיחה
        #[arg(long, value_name = "סיבה")]
        reason: String,
        /// שם המשתמש הפותח
        #[arg(long, value_name = "משתמש")]
        user: String,
    },
}

/// The first day of a month typed as `YYYY-MM`.
fn month(typed: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(&format!("{typed}-01"), "%Y-%m-%d")
        .ok()
        .filter(|_| typed.len() == 7)
        .ok_or_else(|| "חודש נכתב כך: 2026-03".to_owned())
}

pub fn run(command: PeriodCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        PeriodCommand::Close { month } => {
            book.close_month(month)?;
            println!("החודש {} נסגר", month.format("%Y-%m"));
        }
        PeriodCommand::Reopen {
            month,
            reason,
            user,
        } => {
            book.reopen_month(month, &user, &reason)?;
            println!("החודש {} נפתח מחדש", month.format("%Y-%m"));
        }
    }
    Ok(())
}
