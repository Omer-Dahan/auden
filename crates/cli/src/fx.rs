//! The `auden fx` subcommands: currency codes and daily exchange rates of the `--book` book.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::{Rate, RateError};
use auden_store::{BookDb, BusinessDb, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const HELP_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nפקודות:\n{subcommands}\n\nאפשרויות:\n{options}";
const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum FxCommand {
    /// שערי חליפין יומיים
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx rate <פקודה>"
    )]
    Rate(RateCommand),
    /// קודי מטבע
    #[command(
        subcommand,
        help_template = HELP_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx code <פקודה>"
    )]
    Code(CodeCommand),
}

#[derive(Subcommand)]
pub enum RateCommand {
    /// קליטה או עדכון של שער
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx rate set --code <קוד> --date <תאריך> --rate <שער>"
    )]
    Set {
        /// קוד המטבע
        #[arg(long, value_name = "קוד")]
        code: String,
        /// תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        date: String,
        /// שקלים ליחידת מטבע אחת
        #[arg(long, value_name = "שער")]
        rate: String,
    },
    /// רשימת השערים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx rate list [--code <קוד>] [--from <תאריך>] [--to <תאריך>]"
    )]
    List {
        /// קוד המטבע (ללא קוד: כל המטבעות)
        #[arg(long, value_name = "קוד")]
        code: Option<String>,
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: Option<String>,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum CodeCommand {
    /// הוספת קוד מטבע, או עדכון שמו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx code add --code <קוד> --name <שם>"
    )]
    Add {
        /// שלוש אותיות, למשל USD
        #[arg(long, value_name = "קוד")]
        code: String,
        /// שם המטבע
        #[arg(long, value_name = "שם")]
        name: String,
    },
    /// רשימת קודי המטבע
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> fx code list"
    )]
    List,
}

pub fn run(command: FxCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        FxCommand::Rate(RateCommand::Set { code, date, rate }) => {
            let rate: Rate = rate.parse().map_err(StoreError::from)?;
            set_rate(&book, &code, &date, rate)
        }
        FxCommand::Rate(RateCommand::List { code, from, to }) => {
            let from = from.as_deref().map(parse_date).transpose()?;
            let to = to.as_deref().map(parse_date).transpose()?;
            let rates = book.exchange_rates(code.as_deref(), from, to)?;
            println!("מטבע | תאריך | שער");
            for (code, date, rate) in &rates {
                println!("{code} | {date} | {rate}");
            }
            println!("מספר שערים: {}", rates.len());
            Ok(())
        }
        FxCommand::Code(CodeCommand::Add { code, name }) => {
            book.add_currency(&code, &name)?;
            println!("קוד המטבע נשמר");
            Ok(())
        }
        FxCommand::Code(CodeCommand::List) => {
            println!("קוד | שם");
            for (code, name) in book.currencies()? {
                println!("{code} | {name}");
            }
            Ok(())
        }
    }
}

fn set_rate(book: &BookDb, code: &str, date: &str, rate: Rate) -> Result<(), CliError> {
    let date = parse_date(date)?;
    match book.add_exchange_rate(code, date, rate) {
        Err(StoreError::Rate(RateError::Duplicate { .. })) => {
            book.update_exchange_rate(code, date, rate)?;
        }
        added => added?,
    }
    println!("השער נשמר");
    Ok(())
}
