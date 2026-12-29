//! The `auden role` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::user::Permission;
use auden_store::{BusinessDb, StoreError};
use clap::Subcommand;

use crate::doc::user;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum RoleCommand {
    /// הוספת תפקיד
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> role add <תפקיד> [--permission <הרשאה>]"
    )]
    Add {
        /// שם התפקיד
        #[arg(value_name = "תפקיד")]
        name: String,
        /// manage-settings, issue-documents, void-documents, manage-users או view-reports.
        /// אפשר לחזור על האפשרות
        #[arg(long = "permission", value_name = "הרשאה")]
        permissions: Vec<String>,
    },
    /// רשימת התפקידים והרשאותיהם
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> role list"
    )]
    List,
    /// מתן הרשאה לתפקיד
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> role grant <תפקיד> <הרשאה>"
    )]
    Grant {
        /// שם התפקיד
        #[arg(value_name = "תפקיד")]
        role: String,
        /// manage-settings, issue-documents, void-documents, manage-users או view-reports
        #[arg(value_name = "הרשאה")]
        permission: String,
    },
}

pub fn run(command: RoleCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        RoleCommand::Add { name, permissions } => {
            let permissions = permissions
                .iter()
                .map(|code| code.parse())
                .collect::<Result<Vec<Permission>, _>>()
                .map_err(StoreError::from)?;
            book.add_role(&user(), &name, &permissions)?;
            println!("התפקיד נוסף: {}", name.trim());
        }
        RoleCommand::List => {
            println!("תפקיד | הרשאות");
            for role in book.list_roles()? {
                let permissions: Vec<String> = role
                    .permissions
                    .iter()
                    .map(|p| format!("{} ({})", p.label(), p.code()))
                    .collect();
                println!("{} | {}", role.name, permissions.join(", "));
            }
        }
        RoleCommand::Grant { role, permission } => {
            let permission: Permission = permission.parse().map_err(StoreError::from)?;
            book.grant_permission(&user(), &role, permission)?;
            println!(
                "ההרשאה ניתנה לתפקיד {}: {}",
                role.trim(),
                permission.label()
            );
        }
    }
    Ok(())
}
