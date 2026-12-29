//! The `auden check` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::cheque::ChequeDirection;
use auden_core::journal::parse_date;
use auden_store::{BusinessDb, ChequeSelector, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const DUE_DATE_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum CheckCommand {
    /// תיקון תאריכי פרעון
    #[command(
        help_template = DUE_DATE_TEMPLATE,
        override_usage = "auden --book <מספר עסק> check due-date <מספר צ'ק> --date <תאריך> \
                          [אפשרויות]"
    )]
    DueDate {
        /// מספר הצ'ק
        #[arg(value_name = "מספר צ'ק")]
        number: u64,
        /// תאריך הפרעון החדש (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        date: String,
        /// מספר בנק, אם יש כמה צ'קים באותו מספר
        #[arg(long, value_name = "בנק")]
        bank: Option<u32>,
        /// מספר סניף
        #[arg(long, value_name = "סניף")]
        branch: Option<u32>,
        /// כיוון הצ'ק: received (התקבל) או issued (הונפק)
        #[arg(long, value_name = "כיוון", value_parser = ["received", "issued"])]
        direction: Option<String>,
        /// שם המשתמש. בלעדיו שם המשתמש של המערכת
        #[arg(long, value_name = "שם")]
        user: Option<String>,
    },
}

pub fn run(command: CheckCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let business = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&business)?;
    match command {
        CheckCommand::DueDate {
            number,
            date,
            bank,
            branch,
            direction,
            user,
        } => {
            let selector = ChequeSelector {
                number,
                bank,
                branch,
                direction: direction.map(|code| match code.as_str() {
                    "issued" => ChequeDirection::Issued,
                    // The parser allows only one other value.
                    _ => ChequeDirection::Received,
                }),
            };
            let user = user
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_default();
            let cheque = book.set_cheque_due_date(selector, parse_date(&date)?, &user)?;
            println!(
                "תאריך הפרעון של צ'ק {} עודכן ל-{}",
                cheque.number, cheque.due
            );
        }
    }
    Ok(())
}
