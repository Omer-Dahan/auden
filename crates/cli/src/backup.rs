//! The `auden backup` and `auden maintenance` subcommands.

use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

use auden_core::money::format_agorot;
use auden_store::{
    BackupContents, BookDb, BusinessDb, Imported, OptionScreen, StoreError, create_backup,
    is_backup_file, list_backups, restore_backup, restore_business, verify_backup,
};
use clap::{Args, Subcommand};
use tempfile::{NamedTempFile, TempDir};
use zip::write::SimpleFileOptions;
use zip::{AesMode, ZipArchive, ZipWriter};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const ARGS_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";
const GROUP_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nפקודות:\n{subcommands}\n\nאפשרויות:\n{options}";

/// The extension of a protected file, a zip that 7-Zip and WinRAR open with the password.
const PROTECTED: &str = "zip";
/// The one entry of a protected file. A zip does not encrypt names, so it says nothing.
const ENTRY: &str = "backup.auden-backup";
const MIN_PASSWORD: usize = 8;

#[derive(Subcommand)]
pub enum BackupCommand {
    /// גיבוי עסק אחד לקובץ אחד
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}",
        override_usage = "auden --book <מספר עסק> backup create --to <תיקייה>"
    )]
    Create {
        /// תיקיית הגיבויים
        #[arg(long, value_name = "תיקייה")]
        to: PathBuf,
        /// קובץ מוגן בסיסמה, לשליחה לרואה החשבון. הסיסמה נקראת מהקלט, פעמיים
        #[arg(long)]
        protected: bool,
    },
    /// שחזור קובץ גיבוי: עסק אל רשימת עוסקים, או קובץ מתיקיית גיבוי ישנה לנתיב חדש
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}",
        override_usage = "auden [--book <מספר עסק>] backup restore <קובץ> --to <נתיב> [--as <מספר עסק>]"
    )]
    Restore {
        /// קובץ הגיבוי
        #[arg(value_name = "קובץ")]
        file: PathBuf,
        /// בגיבוי של עסק: קובץ רשימת העוסקים. אחרת: נתיב שאינו קיים עדיין
        #[arg(long, value_name = "נתיב")]
        to: PathBuf,
        /// שחזור תחת מספר עסק אחר
        #[arg(long = "as", value_name = "מספר")]
        as_number: Option<String>,
    },
    /// הגיבויים שבתיקייה
    #[command(help_template = ARGS_TEMPLATE)]
    List {
        /// תיקיית הגיבויים
        #[arg(value_name = "תיקייה")]
        dir: PathBuf,
    },
    /// בדיקה שאפשר לשחזר גיבוי
    #[command(help_template = ARGS_TEMPLATE)]
    Verify {
        /// קובץ גיבוי או תיקיית גיבוי ישנה
        #[arg(value_name = "נתיב")]
        path: PathBuf,
    },
}

/// `None` when the command needs a book and none was selected.
pub fn run(
    command: BackupCommand,
    db_path: &Path,
    business: Option<&str>,
) -> Option<Result<(), CliError>> {
    match command {
        BackupCommand::Create { to, protected } => business.map(|business| {
            if protected {
                create_protected(db_path, business, &to)
            } else {
                Ok(create(db_path, business, &to)?)
            }
        }),
        BackupCommand::Restore {
            file,
            to,
            as_number,
        } => Some(opened(&file).and_then(|opened| {
            let file = opened.as_ref().map_or(file, |(_, file)| file.clone());
            Ok(restore(&file, &to, business, as_number.as_deref())?)
        })),
        BackupCommand::List { dir } => Some(list(&dir).map_err(CliError::from)),
        BackupCommand::Verify { path } => Some(opened(&path).and_then(|opened| {
            let path = opened.as_ref().map_or(path, |(_, file)| file.clone());
            let contents = verify_backup(&path)?;
            println!("הגיבוי תקין: {}", describe(&contents));
            Ok(())
        })),
    }
}

/// A line of the input. A password is never an argument, which would stay in the shell history
/// and the process list.
fn read_password(prompt: &str) -> Result<String, CliError> {
    eprintln!("{prompt}");
    let mut password = String::new();
    std::io::stdin().lock().read_line(&mut password)?;
    Ok(password.trim_end_matches(['\r', '\n']).to_owned())
}

fn create_protected(db_path: &Path, business: &str, to: &Path) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let password = read_password("סיסמה לקובץ:")?;
    if password.chars().count() < MIN_PASSWORD {
        return Err(CliError::ShortPassword(MIN_PASSWORD));
    }
    if read_password("הסיסמה שוב:")? != password {
        return Err(CliError::PasswordMismatch);
    }
    std::fs::create_dir_all(to)?;
    // The unprotected copy stays in a folder of its owner only, and goes with it.
    let work = TempDir::new_in(to)?;
    let plain = create_backup(db_path, &number, work.path())?;
    let mut sealed = NamedTempFile::new_in(to)?;
    let mut zip = ZipWriter::new(sealed.as_file_mut());
    let options = SimpleFileOptions::default()
        .large_file(true)
        .with_aes_encryption(AesMode::Aes256, &password);
    zip.start_file(ENTRY, options)?;
    std::io::copy(&mut File::open(&plain)?, &mut zip)?;
    zip.finish()?.flush()?;

    let stem = plain.file_stem().unwrap_or_default().to_string_lossy();
    let mut target = to.join(format!("{stem}.{PROTECTED}"));
    let mut attempt = 1;
    while target.exists() {
        attempt += 1;
        target = to.join(format!("{stem}-{attempt}.{PROTECTED}"));
    }
    sealed
        .persist_noclobber(&target)
        .map_err(|failed| failed.error)?;
    println!("הקובץ המוגן נוצר:");
    println!("{}", target.display());
    Ok(())
}

/// The backup inside a protected file, in a folder that is removed when dropped. `None` for any
/// other path.
fn opened(file: &Path) -> Result<Option<(TempDir, PathBuf)>, CliError> {
    if !file.is_file() || file.extension().is_none_or(|found| found != PROTECTED) {
        return Ok(None);
    }
    let mut zip = ZipArchive::new(File::open(file)?)?;
    let password = read_password("סיסמת הקובץ:")?;
    let mut entry = zip.by_name_decrypt(ENTRY, password.as_bytes())?;
    let work = TempDir::new()?;
    let plain = work.path().join(ENTRY);
    let mut content = Vec::new();
    // The whole entry is authenticated by the time its end is reached.
    entry
        .read_to_end(&mut content)
        .map_err(|_| CliError::ProtectedDamaged)?;
    std::fs::write(&plain, content)?;
    Ok(Some((work, plain)))
}

fn restore(
    file: &Path,
    to: &Path,
    business: Option<&str>,
    as_number: Option<&str>,
) -> Result<(), StoreError> {
    if !is_backup_file(file) {
        restore_backup(file, to)?;
        println!("הגיבוי שוחזר אל {}", to.display());
        return Ok(());
    }
    let business = business.map(str::parse).transpose()?;
    let as_number = as_number.map(str::parse).transpose()?;
    let done = restore_business(file, to, business.as_ref(), as_number.as_ref())?;
    if done.number != done.backed_up {
        eprintln!(
            "אזהרה: הגיבוי נלקח מעסק {} ושוחזר תחת המספר {}. יש לבדוק את פרטי ההדפסה",
            done.backed_up, done.number
        );
    }
    println!("הגיבוי שוחזר אל {}", done.book.display());
    Ok(())
}

fn list(dir: &Path) -> Result<(), StoreError> {
    for backup in list_backups(dir)? {
        let contents = match &backup.contents {
            Ok(contents) => describe(contents),
            Err(err) => format!("לא תקין: {err}"),
        };
        println!("{}\t{contents}", backup.path.display());
    }
    Ok(())
}

fn describe(contents: &BackupContents) -> String {
    match contents {
        BackupContents::Business(business) => format!("{} {}", business.number, business.name),
        BackupContents::Folder(numbers) if numbers.is_empty() => "קובץ נתונים".to_owned(),
        BackupContents::Folder(numbers) => format!("תיקייה ישנה: {}", numbers.join(", ")),
    }
}

fn create(db_path: &Path, business: &str, to: &Path) -> Result<(), StoreError> {
    let backup = create_backup(db_path, &business.parse()?, to)?;
    println!("הגיבוי נוצר:");
    println!("{}", backup.display());
    Ok(())
}

#[derive(Args)]
pub struct Directory {
    /// התיקייה
    #[arg(long, value_name = "תיקייה")]
    to: PathBuf,
}

#[derive(Args)]
pub struct SourceDirectory {
    /// קובץ הגיבוי שיוצא, או תיקייה ישנה
    #[arg(long, value_name = "נתיב")]
    from: PathBuf,
}

#[derive(Args)]
pub struct SourceBusiness {
    /// מספר העסק שממנו מעתיקים
    #[arg(long, value_name = "מספר")]
    from: String,
}

#[derive(Args)]
pub struct TextFile {
    /// קובץ טקסט בקידוד UTF-8, מופרד בפסיקים או בטאבים, עם שורת כותרות
    #[arg(long, value_name = "קובץ")]
    file: PathBuf,
}

#[derive(Subcommand)]
pub enum MaintenanceCommand {
    /// יצוא נתונים לתוכנה זרה
    #[command(help_template = OPTIONS_TEMPLATE)]
    ForeignExport(Directory),
    /// יבוא נתונים מתוכנה זרה
    #[command(help_template = OPTIONS_TEMPLATE)]
    ForeignImport(SourceDirectory),
    /// יצוא נתונים למחשב אחר
    #[command(help_template = OPTIONS_TEMPLATE)]
    PcExport(Directory),
    /// יבוא נתונים ממחשב אחר
    #[command(help_template = OPTIONS_TEMPLATE)]
    PcImport(SourceDirectory),
    /// העברת נתוני כרטיסים מעסק אחר
    #[command(help_template = OPTIONS_TEMPLATE)]
    TransferCards(SourceBusiness),
    /// העברת נתוני פריטים מעסק אחר
    #[command(help_template = OPTIONS_TEMPLATE)]
    TransferItems(SourceBusiness),
    /// יבוא כרטיסי חשבון מקובץ טקסט
    #[command(help_template = OPTIONS_TEMPLATE)]
    ImportAccounts(TextFile),
    /// יבוא כרטיסי פריטים מקובץ טקסט
    #[command(help_template = OPTIONS_TEMPLATE)]
    ImportItems(TextFile),
    /// יבוא מסמכים מתוכנה זרה
    #[command(help_template = OPTIONS_TEMPLATE)]
    ImportDocuments(TextFile),
    /// יבוא קבלות מתוכנה זרה
    #[command(help_template = OPTIONS_TEMPLATE)]
    ImportReceipts(TextFile),
    /// בחירת מדפסת
    #[command(subcommand, help_template = GROUP_TEMPLATE)]
    Printer(PrinterCommand),
    /// תוכניות שרות
    #[command(subcommand, help_template = GROUP_TEMPLATE)]
    Utility(UtilityCommand),
    /// העברת שנה
    #[command(help_template = OPTIONS_TEMPLATE)]
    YearTransfer {
        /// שנת המס לסגירה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חשבון הון שאליו מועבר הרווח או ההפסד
        #[arg(long, value_name = "קוד")]
        profit_account: u32,
    },
    /// עיצוב ממשק משתמש
    #[command(subcommand, help_template = GROUP_TEMPLATE)]
    UiLayout(LayoutCommand),
}

#[derive(Subcommand)]
pub enum PrinterCommand {
    /// המדפסות המותקנות במחשב
    #[command(help_template = OPTIONS_TEMPLATE)]
    List,
    /// קביעת המדפסת של העסק
    #[command(help_template = ARGS_TEMPLATE)]
    Set {
        /// שם המדפסת
        #[arg(value_name = "שם")]
        name: String,
    },
    /// המדפסת שנבחרה
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
}

#[derive(Subcommand)]
pub enum UtilityCommand {
    /// בדיקת תקינות הנתונים
    #[command(help_template = OPTIONS_TEMPLATE)]
    Check,
    /// כיווץ קובץ הנתונים
    #[command(help_template = OPTIONS_TEMPLATE)]
    Compact,
}

#[derive(Subcommand)]
pub enum LayoutCommand {
    /// ההגדרות השמורות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
    /// שינוי הגדרות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Set {
        /// light או dark
        #[arg(long, value_name = "ערכה")]
        theme: Option<String>,
        /// 12 עד 24
        #[arg(long, value_name = "גודל")]
        font_size: Option<String>,
        /// comfortable או compact
        #[arg(long, value_name = "צפיפות")]
        density: Option<String>,
    },
    /// חזרה לברירת המחדל
    #[command(help_template = OPTIONS_TEMPLATE)]
    Reset,
}

pub fn maintain(
    command: MaintenanceCommand,
    db_path: &Path,
    business: &str,
) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    // A backup only reads its source, so the registry is not opened for writing first.
    if let MaintenanceCommand::PcExport(Directory { to }) = &command {
        create(db_path, business, to)?;
        return Ok(());
    }
    let db = BusinessDb::open(db_path)?;
    // The import moves the whole business, so the book must not be opened, or created, first.
    if let MaintenanceCommand::PcImport(SourceDirectory { from }) = &command {
        db.import_business(from, &number)?;
        println!("העסק {number} יובא");
        return Ok(());
    }
    let book = db.open_book(&number)?;
    let source = |from: &str| -> Result<BookDb, CliError> {
        let from = from.parse().map_err(StoreError::from)?;
        Ok(db.open_book(&from)?)
    };
    match command {
        MaintenanceCommand::PcExport(_) | MaintenanceCommand::PcImport(_) => {}
        MaintenanceCommand::ForeignExport(Directory { to }) => {
            for path in book.export_foreign(&to)? {
                println!("{}", path.display());
            }
        }
        MaintenanceCommand::ForeignImport(SourceDirectory { from }) => {
            let done = book.import_foreign(&from)?;
            report("חשבונות", done.accounts);
            report("כרטיסים", done.cards);
            report("פריטים", done.items);
            report("פקודות יומן", done.entries);
        }
        MaintenanceCommand::TransferCards(SourceBusiness { from }) => {
            let (accounts, cards) = book.copy_cards_from(&source(&from)?)?;
            report("חשבונות", accounts);
            report("כרטיסים", cards);
        }
        MaintenanceCommand::TransferItems(SourceBusiness { from }) => {
            report("פריטים", book.copy_items_from(&source(&from)?)?);
        }
        MaintenanceCommand::ImportAccounts(TextFile { file }) => {
            report("חשבונות", book.import_accounts_file(&file)?);
        }
        MaintenanceCommand::ImportItems(TextFile { file }) => {
            report("פריטים", book.import_items_file(&file)?);
        }
        MaintenanceCommand::ImportDocuments(TextFile { file }) => {
            report("מסמכים", book.import_documents_file(&file)?);
        }
        MaintenanceCommand::ImportReceipts(TextFile { file }) => {
            report("קבלות", book.import_receipts_file(&file)?);
        }
        MaintenanceCommand::Printer(command) => printer(&book, command)?,
        MaintenanceCommand::Utility(UtilityCommand::Check) => {
            let problems = book.check_database()?;
            if problems.is_empty() {
                println!("הנתונים תקינים");
            }
            for problem in problems {
                println!("{problem}");
            }
        }
        MaintenanceCommand::Utility(UtilityCommand::Compact) => {
            book.compact_database()?;
            println!("קובץ הנתונים כווץ");
        }
        MaintenanceCommand::YearTransfer {
            year,
            profit_account,
        } => {
            let balances = book.transfer_year(year, profit_account)?;
            println!("שנת {year} נסגרה, יתרות הפתיחה של השנה הבאה:");
            for (account, balance) in balances {
                let side = if balance > 0 { "חובה" } else { "זכות" };
                println!("{account} | {side} | {}", format_agorot(balance.abs()));
            }
        }
        MaintenanceCommand::UiLayout(command) => layout(&book, command)?,
    }
    Ok(())
}

fn report(what: &str, done: Imported) {
    println!("{what}: נוספו {}, כבר קיימים {}", done.added, done.skipped);
}

fn printer(book: &BookDb, command: PrinterCommand) -> Result<(), CliError> {
    match command {
        PrinterCommand::List => {
            // CUPS. A machine without it has no printer list to offer.
            let names = std::process::Command::new("lpstat")
                .arg("-e")
                .output()
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                .unwrap_or_default();
            if names.trim().is_empty() {
                println!("לא נמצאו מדפסות");
            } else {
                print!("{names}");
            }
        }
        PrinterCommand::Set { name } => {
            book.save_options(OptionScreen::Print, &[("printer", &name)])?;
            println!("המדפסת נשמרה");
        }
        PrinterCommand::Show => {
            let name = book.option(OptionScreen::Print, "printer")?;
            println!("{}", name.as_deref().unwrap_or("לא נבחרה מדפסת"));
        }
    }
    Ok(())
}

fn layout(book: &BookDb, command: LayoutCommand) -> Result<(), CliError> {
    let screen = OptionScreen::Layout;
    match command {
        LayoutCommand::Show => {
            for &(key, label) in screen.keys() {
                let value = book.option(screen, key)?;
                println!("{key} ({label}): {}", value.as_deref().unwrap_or("-"));
            }
        }
        LayoutCommand::Set {
            theme,
            font_size,
            density,
        } => {
            let values: Vec<(&str, &str)> = [
                ("theme", &theme),
                ("font-size", &font_size),
                ("density", &density),
            ]
            .into_iter()
            .filter_map(|(key, value)| Some((key, value.as_deref()?)))
            .collect();
            book.save_options(screen, &values)?;
            println!("ההגדרות נשמרו");
        }
        LayoutCommand::Reset => {
            book.reset_options(screen)?;
            println!("ההגדרות אופסו");
        }
    }
    Ok(())
}
