//! The `auden user` subcommands. They work on the book selected with `--book`.

use std::io::BufRead;
use std::path::Path;

use auden_store::{BusinessDb, NewUser, StoreError};
use clap::Subcommand;

use crate::doc::user;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum UserCommand {
    /// הוספת משתמש. הסיסמה נקראת מהקלט הרגיל
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> user add --username <שם משתמש> --name <שם> \
                          --role <תפקיד>"
    )]
    Add {
        /// שם המשתמש לכניסה
        #[arg(long, value_name = "שם משתמש")]
        username: String,
        /// שם מלא
        #[arg(long, value_name = "שם")]
        name: String,
        /// תפקיד, אפשר לחזור על האפשרות
        #[arg(long = "role", value_name = "תפקיד")]
        roles: Vec<String>,
    },
    /// רשימת המשתמשים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> user list"
    )]
    List,
    /// השבתת משתמש
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> user deactivate <שם משתמש>"
    )]
    Deactivate {
        /// שם המשתמש
        #[arg(value_name = "שם משתמש")]
        username: String,
    },
}

pub fn run(command: UserCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        UserCommand::Add {
            username,
            name,
            roles,
        } => {
            // Not an argument, which would stay in the shell history and the process list.
            eprintln!("סיסמה:");
            let mut password = String::new();
            std::io::stdin().lock().read_line(&mut password)?;
            let new = NewUser {
                username: &username,
                name: &name,
                password: password.trim_end_matches(['\r', '\n']),
                roles: &roles,
            };
            book.add_user(&user(), new)?;
            println!("המשתמש נוסף: {}", username.trim());
        }
        UserCommand::List => {
            println!("שם משתמש | שם | תפקידים | מצב");
            for listed in book.list_users()? {
                println!(
                    "{} | {} | {} | {}",
                    listed.username,
                    listed.name,
                    listed.roles.join(", "),
                    if listed.active {
                        "פעיל"
                    } else {
                        "לא פעיל"
                    },
                );
            }
        }
        UserCommand::Deactivate { username } => {
            book.deactivate_user(&user(), &username)?;
            println!("המשתמש הושבת: {}", username.trim());
        }
    }
    Ok(())
}
