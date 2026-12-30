//! The `auden journal` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::account::Side;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, parse_date};
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BookDb, BusinessDb, EntryEdit, PostOutcome, Signature, StoreError};
use clap::{Args, Subcommand};

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum JournalCommand {
    /// קליטת פקודת יומן
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal post --date <תאריך> --ref <אסמכתא> \
                          --debit <חשבון:סכום> --credit <חשבון:סכום> [אפשרויות]"
    )]
    Post(PostArgs),
    /// פקודות היומן בתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal list --from <תאריך> --to <תאריך>"
    )]
    List {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// עדכון פקודת יומן שנקלטה ידנית
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal edit --ref <אסמכתא> --user <שם> \
                          --reason <סיבה> [אפשרויות]"
    )]
    Edit(EditArgs),
}

#[derive(Args)]
pub struct EditArgs {
    /// אסמכתא של הפקודה
    #[arg(long = "ref", value_name = "אסמכתא")]
    reference: String,
    /// מספר הפקודה באסמכתא (ברירת מחדל: 1)
    #[arg(
        long,
        value_name = "מספר",
        default_value_t = 1,
        hide_default_value = true
    )]
    number: u32,
    /// תאריך חדש (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: Option<String>,
    /// תיאור חדש
    #[arg(long, value_name = "תיאור")]
    description: Option<String>,
    /// שורת חובה. שורות חדשות מחליפות את כל שורות הפקודה
    #[arg(long, value_name = "חשבון:סכום")]
    debit: Vec<String>,
    /// שורת זכות
    #[arg(long, value_name = "חשבון:סכום")]
    credit: Vec<String>,
    /// שם המשתמש המעדכן
    #[arg(long, value_name = "שם")]
    user: String,
    /// סיבת העדכון
    #[arg(long, value_name = "סיבה")]
    reason: String,
}

#[derive(Args)]
pub struct PostArgs {
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// אסמכתא
    #[arg(long = "ref", value_name = "אסמכתא")]
    reference: String,
    /// מספר הפקודה באסמכתא (ברירת מחדל: 1)
    #[arg(
        long,
        value_name = "מספר",
        default_value_t = 1,
        hide_default_value = true
    )]
    number: u32,
    /// תיאור
    #[arg(
        long,
        value_name = "תיאור",
        default_value = "",
        hide_default_value = true
    )]
    description: String,
    /// שורת חובה, אפשר לחזור על האפשרות
    #[arg(long, value_name = "חשבון:סכום")]
    debit: Vec<String>,
    /// שורת זכות, אפשר לחזור על האפשרות
    #[arg(long, value_name = "חשבון:סכום")]
    credit: Vec<String>,
    /// שמירה כטיוטה
    #[arg(long)]
    draft: bool,
}

impl PostArgs {
    fn into_entry(self) -> Result<JournalEntry, CliError> {
        let lines = parse_lines(&self.debit, &self.credit)?;
        Ok(JournalEntry {
            date: parse_date(&self.date)?,
            reference: self.reference,
            number: self.number,
            description: self.description,
            status: if self.draft {
                EntryStatus::Draft
            } else {
                EntryStatus::Open
            },
            lines,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error(transparent)]
    Import(#[from] crate::import::Refusal),
    #[error("ערך לא תקין: {0} (בתבנית מזהה:on|off, ואפשר להוסיף :מקום)")]
    HomeItem(String),
    #[error("אפשר לציין --pad-number רק לסוג pad-invoice")]
    PadNumber,
    #[error("שגיאת קובץ: {0}")]
    Io(#[from] std::io::Error),
    #[error("אפשר לייצא רק לקובץ עם סיומת .csv: {}", .0.display())]
    NotCsv(std::path::PathBuf),
    #[error("הקובץ כבר קיים: {} (להחלפה יש להוסיף --force)", .0.display())]
    CsvExists(std::path::PathBuf),
    #[error("שורת פקודה לא תקינה: {0} (בתבנית חשבון:סכום, ואפשר להוסיף :קוד פרויקט)")]
    Line(String),
    #[error(transparent)]
    Amount(#[from] auden_core::money::AmountError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error(transparent)]
    Cash(#[from] auden_core::cash_book::CashError),
    #[error(transparent)]
    Document(#[from] auden_core::document::DocumentError),
    #[error("שורת מסמך לא תקינה: {0} (בתבנית תיאור|כמות|מחיר, ואפשר להוסיף |קוד מיון)")]
    DocumentLine(String),
    #[error("סוג תקבול לא מוכר: {0} (אפשרי: receipt או קבלה)")]
    PaymentType(String),
    #[error("מספר מסמך לא תקין: {0}")]
    DocumentNumber(String),
    #[error("שיעור מע\"מ לא תקין: {0} (באחוזים, עד שתי ספרות אחרי הנקודה)")]
    VatRate(String),
    #[error(transparent)]
    Receipt(#[from] auden_core::receipt::ReceiptError),
    #[error("שורת תשלום לא תקינה: {0} (אמצעי|סכום, ובצ'ק גם |בנק|סניף|מספר|תאריך פירעון)")]
    PaymentLine(String),
    #[error(transparent)]
    Deposit(#[from] auden_core::deposit::DepositError),
    #[error(transparent)]
    Bank(#[from] auden_core::bank::BankError),
    #[error("שורת הפקדה לא תקינה: {0} (בתבנית מספר קבלה|מספר שורה)")]
    DepositLine(String),
    #[error("חשבון בנק לא תקין: {0} (בתבנית בנק|סניף|מספר חשבון)")]
    BankAccountText(String),
    #[error(
        "שורת הוצאה לא תקינה: {0} (בתבנית תיאור|סכום|חשבון, ואפשר להוסיף |שיעור מע\"מ|סכום מע\"מ)"
    )]
    ExpenseLine(String),
    #[error("שורת סגירה לא תקינה: {0} (בתבנית סוג|מספר|סכום)")]
    ClosingLine(String),
    #[error("תא לא תקין: {0} (בתבנית מספרי כרטיסים|שדה|ערך)")]
    Cell(String),
}

fn parse_lines(debit: &[String], credit: &[String]) -> Result<Vec<JournalLine>, CliError> {
    let debits = debit.iter().map(|text| parse_line(text, Side::Debit));
    let credits = credit.iter().map(|text| parse_line(text, Side::Credit));
    debits.chain(credits).collect()
}

fn edit(book: &BookDb, args: EditArgs) -> Result<(), CliError> {
    let lines = parse_lines(&args.debit, &args.credit)?;
    let changes = EntryEdit {
        date: args.date.as_deref().map(parse_date).transpose()?,
        description: args.description,
        lines: (!lines.is_empty()).then_some(lines),
    };
    let by = Signature {
        user: &args.user,
        reason: &args.reason,
    };
    let changed = book.edit_entry(&args.reference, args.number, &changes, by)?;
    println!("עודכנו {changed} שדות");
    Ok(())
}

fn parse_line(text: &str, side: Side) -> Result<JournalLine, CliError> {
    let invalid = || CliError::Line(text.to_owned());
    let (account, rest) = text.split_once(':').ok_or_else(invalid)?;
    let (amount, project) = match rest.split_once(':') {
        Some((amount, code)) => (amount, Some(code.trim().parse().map_err(|_| invalid())?)),
        None => (rest, None),
    };
    Ok(JournalLine {
        account: account.trim().parse().map_err(|_| invalid())?,
        side,
        amount: parse_agorot(amount)?,
        project,
    })
}

pub fn run(command: JournalCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        JournalCommand::Post(args) => {
            let posted = book.post_entry(&args.into_entry()?)?;
            let message = match posted.outcome {
                PostOutcome::Created => "הפקודה נקלטה",
                PostOutcome::Unchanged => "הפקודה כבר נקלטה, לא בוצע שינוי",
                PostOutcome::Opened => "הטיוטה נפתחה",
            };
            println!("{message}, מספר {}", posted.id);
        }
        JournalCommand::Edit(args) => edit(&book, args)?,
        JournalCommand::List { from, to } => {
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let entries = book.list_entries(from, to)?;
            println!("פקודות יומן לתקופה {from} עד {to}");
            if entries.is_empty() {
                println!("לא נמצאו פקודות");
            }
            for entry in entries {
                println!(
                    "{} | אסמכתא {} מספר {} | {} | {}",
                    entry.date,
                    entry.reference,
                    entry.number,
                    entry.status.label(),
                    entry.description,
                );
                for line in entry.lines {
                    println!(
                        "    {} | {} {}",
                        line.account,
                        line.side.label(),
                        format_agorot(line.amount),
                    );
                }
            }
        }
    }
    Ok(())
}
