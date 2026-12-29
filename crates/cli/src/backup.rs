//! The `auden backup` subcommands.

use std::path::{Path, PathBuf};

use auden_store::{StoreError, create_backup, restore_backup};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum BackupCommand {
    /// גיבוי רשימת העוסקים וספר של עסק אחד
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}",
        override_usage = "auden --book <מספר עסק> backup create --to <תיקייה>"
    )]
    Create {
        /// תיקיית הגיבויים
        #[arg(long, value_name = "תיקייה")]
        to: PathBuf,
    },
    /// שחזור קובץ גיבוי לנתיב חדש
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}",
        override_usage = "auden backup restore <קובץ> --to <נתיב>"
    )]
    Restore {
        /// קובץ הגיבוי
        #[arg(value_name = "קובץ")]
        file: PathBuf,
        /// נתיב היעד, שאינו קיים עדיין
        #[arg(long, value_name = "נתיב")]
        to: PathBuf,
    },
}

/// `None` when the command needs a book and none was selected.
pub fn run(
    command: BackupCommand,
    db_path: &Path,
    business: Option<&str>,
) -> Option<Result<(), StoreError>> {
    match command {
        BackupCommand::Create { to } => business.map(|business| create(db_path, business, &to)),
        BackupCommand::Restore { file, to } => {
            Some(restore_backup(&file, &to).map(|()| println!("הגיבוי שוחזר אל {}", to.display())))
        }
    }
}

fn create(db_path: &Path, business: &str, to: &Path) -> Result<(), StoreError> {
    let backup = create_backup(db_path, &business.parse()?, to)?;
    println!("הגיבוי נוצר:");
    println!("{}", backup.registry.display());
    println!("{}", backup.book.display());
    Ok(())
}
