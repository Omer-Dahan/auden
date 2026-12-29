//! The `auden budget` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::budget::BudgetAmount;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BusinessDb, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum BudgetCommand {
    /// קליטת תקציב לחשבון לחודש, במקום הסכום שנקלט קודם
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> budget set --account <קוד> --year <שנה> --month <חודש> --amount <סכום>"
    )]
    Set {
        /// קוד החשבון
        #[arg(long, value_name = "קוד")]
        account: u32,
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חודש (1-12)
        #[arg(long, value_name = "חודש")]
        month: u32,
        /// סכום בשקלים
        #[arg(long, value_name = "סכום")]
        amount: String,
    },
}

pub fn run(command: BudgetCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    let BudgetCommand::Set {
        account,
        year,
        month,
        amount,
    } = command;
    let budget = BudgetAmount {
        account,
        year,
        month,
        amount: parse_agorot(&amount)?,
    };
    book.set_budget(&budget)?;
    println!(
        "נקלט תקציב לחשבון {account} לחודש {month}/{year}: {} ₪",
        format_agorot(budget.amount)
    );
    Ok(())
}
