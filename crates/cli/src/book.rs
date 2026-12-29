//! The `auden book` subcommands.

use std::path::Path;

use auden_store::{BusinessDb, StoreError};
use clap::{Args, Subcommand};

const TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum BookCommand {
    /// הנתיב של קובץ הספר
    #[command(help_template = TEMPLATE, override_usage = "auden book path <מספר>")]
    Path(Target),
    /// יצירת ספר לעסק
    #[command(help_template = TEMPLATE, override_usage = "auden book init <מספר>")]
    Init(Target),
}

#[derive(Args)]
pub struct Target {
    /// מס' עוסק או ח.פ (אפשר גם באמצעות --book)
    #[arg(value_name = "מספר")]
    number: Option<String>,
}

/// Returns `None` when no business number was given, either way.
pub fn run(
    command: BookCommand,
    db_path: &Path,
    selected: Option<&str>,
) -> Option<Result<(), StoreError>> {
    let (BookCommand::Path(target) | BookCommand::Init(target)) = &command;
    let number = target.number.as_deref().or(selected)?;
    Some(execute(&command, db_path, number))
}

fn execute(command: &BookCommand, db_path: &Path, number: &str) -> Result<(), StoreError> {
    let db = BusinessDb::open(db_path)?;
    let number = number.parse()?;
    let path = db.book_path(&number)?;
    match command {
        BookCommand::Path(_) => println!("{}", path.display()),
        BookCommand::Init(_) => {
            db.open_book(&number)?;
            println!("ספר החשבונות מוכן: {}", path.display());
        }
    }
    Ok(())
}
