//! The `auden opening` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::account::Side;
use auden_core::money::format_agorot;
use auden_store::{BusinessDb, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum OpeningCommand {
    /// קביעת יתרת פתיחה לחשבון בשנת מס
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> opening set --year <שנה> --account <קוד> \
                          --amount <אגורות> --side <debit|credit>"
    )]
    Set {
        /// שנת המס
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// קוד החשבון
        #[arg(long, value_name = "קוד")]
        account: u32,
        /// סכום באגורות, אפס מוחק את היתרה
        #[arg(long, value_name = "אגורות")]
        amount: i64,
        /// צד: debit (חובה) או credit (זכות)
        #[arg(long, value_name = "צד")]
        side: Side,
    },
    /// סגירת שנת מס והעברת היתרות לשנה הבאה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> opening close --year <שנה> --profit-account <קוד>"
    )]
    Close {
        /// שנת המס לסגירה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חשבון הון שאליו מועבר הרווח או ההפסד
        #[arg(long, value_name = "קוד")]
        profit_account: u32,
    },
    /// פתיחה מחדש של שנת מס סגורה, נרשמת ביומן הביקורת
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> opening reopen <שנה> --reason <סיבה> --user <משתמש>"
    )]
    Reopen {
        /// שנת המס לפתיחה
        #[arg(value_name = "שנה")]
        year: i32,
        /// סיבת הפתיחה
        #[arg(long, value_name = "סיבה")]
        reason: String,
        /// שם המשתמש הפותח
        #[arg(long, value_name = "משתמש")]
        user: String,
    },
}

pub fn run(command: OpeningCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        OpeningCommand::Set {
            year,
            account,
            amount,
            side,
        } => {
            let totals = book.set_opening(year, account, side, amount)?;
            println!("יתרת הפתיחה של חשבון {account} לשנת {year} נשמרה");
            println!(
                "סה\"כ יתרות פתיחה: חובה {} ₪, זכות {} ₪",
                format_agorot(totals.debit),
                format_agorot(totals.credit)
            );
            if totals.debit != totals.credit {
                println!(
                    "היתרות עדיין אינן מאוזנות, הפרש {} ₪. הדוחות לא יופקו עד לאיזון.",
                    format_agorot((totals.debit - totals.credit).abs())
                );
            }
        }
        OpeningCommand::Close {
            year,
            profit_account,
        } => {
            book.close_year(year, profit_account)?;
            println!("שנת {year} נסגרה, היתרות מועברות לשנה הבאה");
        }
        OpeningCommand::Reopen { year, reason, user } => {
            book.reopen_year(year, &user, &reason)?;
            println!("שנת {year} נפתחה מחדש");
        }
    }
    Ok(())
}
