//! The `auden project` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::project::Project;
use auden_store::{BusinessDb, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// הוספת פרויקט
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> project add --code <קוד> --name <שם> [--inactive]"
    )]
    Add {
        /// קוד הפרויקט
        #[arg(long, value_name = "קוד")]
        code: u32,
        /// שם הפרויקט
        #[arg(long, value_name = "שם")]
        name: String,
        /// פרויקט לא פעיל
        #[arg(long)]
        inactive: bool,
    },
    /// רשימת הפרויקטים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> project list"
    )]
    List,
}

pub fn run(command: ProjectCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        ProjectCommand::Add {
            code,
            name,
            inactive,
        } => {
            book.add_project(&Project {
                code,
                name,
                active: !inactive,
            })?;
            println!("נוסף פרויקט {code}");
        }
        ProjectCommand::List => {
            let projects = book.list_projects()?;
            if projects.is_empty() {
                println!("לא נמצאו פרויקטים");
                return Ok(());
            }
            println!("קוד | שם | מצב");
            for project in projects {
                let state = if project.active {
                    "פעיל"
                } else {
                    "לא פעיל"
                };
                println!("{} | {} | {state}", project.code, project.name);
            }
        }
    }
    Ok(())
}
