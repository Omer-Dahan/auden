//! The `auden doctype` subcommands: the settings of each document type of a book.

use std::path::Path;

use auden_store::{BusinessDb, DocumentType, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum DocTypeCommand {
    /// רשימת סוגי המסמכים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doctype list"
    )]
    List,
    /// שינוי הגדרות של סוג מסמך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doctype set --type <סוג> [אפשרויות]"
    )]
    Set {
        /// סוג המסמך
        #[arg(long = "type", value_name = "סוג")]
        kind: String,
        /// שם לתצוגה
        #[arg(long, value_name = "שם")]
        name: Option<String>,
        /// קוד מיון
        #[arg(long, value_name = "קוד")]
        sort_code: Option<u32>,
        /// רישום ביומן: true או false
        #[arg(long, value_name = "true|false")]
        posting: Option<bool>,
    },
}

pub fn run(command: DocTypeCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    let types = match command {
        DocTypeCommand::List => book.document_types()?,
        DocTypeCommand::Set {
            kind,
            name,
            sort_code,
            posting,
        } => {
            let current = book.document_type(kind.parse()?)?;
            let changed = DocumentType {
                name: name.unwrap_or(current.name),
                sort_code: sort_code.unwrap_or(current.sort_code),
                posts_to_journal: posting.unwrap_or(current.posts_to_journal),
                ..current
            };
            book.save_document_type(&changed)?;
            vec![book.document_type(changed.kind)?]
        }
    };
    println!("סוג | שם | קוד מיון | נרשם ביומן");
    for entry in types {
        println!(
            "{} | {} | {} | {}",
            entry.kind.code(),
            entry.name,
            entry.sort_code,
            if entry.posts_to_journal {
                "כן"
            } else {
                "לא"
            },
        );
    }
    Ok(())
}
