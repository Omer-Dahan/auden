//! The `auden journal` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::account::Side;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, parse_date};
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{
    BookDb, BusinessDb, EntryEdit, EntrySource, JournalFilter, PostOutcome, Signature, SourceKind,
    StoreError,
};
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
    /// פקודות היומן, עם אפשרות לסינון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal list [אפשרויות]"
    )]
    List(ListArgs),
    /// פקודה אחת: שורות, מקור ונעילות
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\n{positionals}\n\n{options}",
        override_usage = "auden --book <מספר עסק> journal show <מזהה>"
    )]
    Show {
        /// מזהה הפקודה, כפי שמופיע ב-journal list
        #[arg(value_name = "מזהה")]
        id: i64,
    },
    /// עדכון פקודת יומן שנקלטה ידנית
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> journal edit --ref <אסמכתא> --user <שם> \
                          --reason <סיבה> [אפשרויות]"
    )]
    Edit(EditArgs),
    /// ביטול פקודה סופית בפקודת סטורנו
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\n{positionals}\n\n{options}",
        override_usage = "auden --book <מספר עסק> journal reverse <מזהה> --date <תאריך> \
                          --user <שם> --reason <סיבה>"
    )]
    Reverse(ReverseArgs),
    /// תיקון פקודה סופית: סטורנו ופקודה חדשה
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\n{positionals}\n\n{options}",
        override_usage = "auden --book <מספר עסק> journal correct <מזהה> --date <תאריך> \
                          --user <שם> --reason <סיבה> [אפשרויות]"
    )]
    Correct(CorrectArgs),
    /// מחיקת טיוטה
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\n{positionals}\n\n{options}",
        override_usage = "auden --book <מספר עסק> journal delete <מזהה> --reason <סיבה>"
    )]
    Delete {
        /// מזהה הטיוטה, כפי שמופיע ב-journal list
        #[arg(value_name = "מזהה")]
        id: i64,
        /// סיבת המחיקה
        #[arg(long, value_name = "סיבה")]
        reason: String,
    },
    /// קליטה סופית של טיוטות, הכול או כלום
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\n{positionals}\n\n{options}",
        override_usage = "auden --book <מספר עסק> journal release <מזהה>..."
    )]
    Release {
        /// מזהי הטיוטות, כפי שמופיעים ב-journal list
        #[arg(value_name = "מזהה", required = true)]
        ids: Vec<i64>,
    },
}

#[derive(Args)]
pub struct ListArgs {
    /// מתאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    from: Option<String>,
    /// עד תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    to: Option<String>,
    /// פקודות עם שורה בחשבון
    #[arg(long, value_name = "חשבון")]
    account: Option<u32>,
    /// טקסט באסמכתא או בתיאור
    #[arg(long, value_name = "טקסט")]
    text: Option<String>,
    /// סכום של שורה או סה\"כ הפקודה
    #[arg(long, value_name = "סכום")]
    amount: Option<String>,
    /// מקור: manual, document, receipt או bank
    #[arg(long, value_name = "מקור")]
    source: Option<String>,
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
pub struct ReverseArgs {
    /// מזהה הפקודה, כפי שמופיע ב-journal list
    #[arg(value_name = "מזהה")]
    id: i64,
    /// תאריך הסטורנו (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// שם המשתמש המעדכן
    #[arg(long, value_name = "שם")]
    user: String,
    /// סיבת הביטול
    #[arg(long, value_name = "סיבה")]
    reason: String,
}

#[derive(Args)]
pub struct CorrectArgs {
    #[command(flatten)]
    storno: ReverseArgs,
    /// תאריך הפקודה החדשה (ברירת מחדל: תאריך המקור)
    #[arg(long, value_name = "תאריך")]
    new_date: Option<String>,
    /// תיאור חדש
    #[arg(long, value_name = "תיאור")]
    description: Option<String>,
    /// שורת חובה. שורות חדשות מחליפות את כל שורות הפקודה
    #[arg(long, value_name = "חשבון:סכום")]
    debit: Vec<String>,
    /// שורת זכות
    #[arg(long, value_name = "חשבון:סכום")]
    credit: Vec<String>,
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
    #[error("שורה לא תקינה: {0} (בתבנית j12.1)")]
    CardLineText(String),
    #[error("השורה {line} אינה בחשבון {account}")]
    CardLineAccount {
        line: auden_core::card_match::LineId,
        account: u32,
    },
    #[error(transparent)]
    CardMatch(#[from] auden_core::card_match::CardMatchError),
    #[error("נמצאו התאמות לא תקינות: {0}")]
    CardCheck(usize),
    #[error("מקור לא מוכר: {0} (אפשרי: manual, document, receipt, bank)")]
    Source(String),
    #[error(transparent)]
    Import(#[from] crate::import::Refusal),
    #[error("ערך לא תקין: {0} (בתבנית מזהה:on|off, ואפשר להוסיף :מקום)")]
    HomeItem(String),
    #[error("אפשר לציין --pad-number רק לסוג pad-invoice")]
    PadNumber,
    #[error("שגיאת קובץ: {0}")]
    Io(#[from] std::io::Error),
    #[error("הסיסמה קצרה מדי, נדרשים {0} תווים לפחות")]
    ShortPassword(usize),
    #[error("שתי הסיסמאות אינן זהות")]
    PasswordMismatch,
    #[error("לא הוזן מפתח")]
    NoKey,
    #[error("יש לבחור חשבון בנק עם --account")]
    AiNeedsAccount,
    #[error("פעולה לא מוכרת: {0} (הרשימה ב-ai actions)")]
    AiAction(String),
    #[error("בחירה לא תקינה: {0} (מספרי הצעות מופרדים בפסיק, או all). לא נשמר דבר")]
    AiChoice(String),
    #[error("כדי לקבוע הסכמה, מצב אישור או פעולות אוטומטיות יש לבחור עסק עם --book")]
    AiNeedsBook,
    #[error("{0}")]
    Ai(#[from] auden_ai::AiError),
    #[error("הסיסמה שגויה או שהקובץ המוגן פגום")]
    ProtectedDamaged,
    #[error("שגיאה בקובץ המוגן: {0}")]
    Zip(zip::result::ZipError),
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
    #[error(transparent)]
    TaxAllocation(#[from] auden_core::tax_allocation::TaxAllocationError),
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

fn reverse(book: &BookDb, args: ReverseArgs) -> Result<(), CliError> {
    let by = Signature {
        user: &args.user,
        reason: &args.reason,
    };
    let storno = book.reverse(args.id, parse_date(&args.date)?, by)?;
    println!("נקלטה פקודת סטורנו, מספר {storno}");
    Ok(())
}

fn correct(book: &BookDb, args: CorrectArgs) -> Result<(), CliError> {
    let lines = parse_lines(&args.debit, &args.credit)?;
    let changes = EntryEdit {
        date: args.new_date.as_deref().map(parse_date).transpose()?,
        description: args.description,
        lines: (!lines.is_empty()).then_some(lines),
    };
    let storno = args.storno;
    let by = Signature {
        user: &storno.user,
        reason: &storno.reason,
    };
    let done = book.correct(storno.id, parse_date(&storno.date)?, &changes, by)?;
    println!(
        "נקלטו פקודת סטורנו, מספר {}, ופקודה מתוקנת, מספר {}",
        done.storno, done.correction
    );
    Ok(())
}

fn list(book: &BookDb, args: ListArgs) -> Result<(), CliError> {
    let source = |code: String| {
        SourceKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
            .ok_or(CliError::Source(code))
    };
    let filter = JournalFilter {
        from: args.from.as_deref().map(parse_date).transpose()?,
        to: args.to.as_deref().map(parse_date).transpose()?,
        account: args.account,
        text: args.text,
        amount: args.amount.as_deref().map(parse_agorot).transpose()?,
        source: args.source.map(source).transpose()?,
    };
    let found = book.find_entries(&filter)?;
    match (filter.from, filter.to) {
        (Some(from), Some(to)) => println!("פקודות יומן לתקופה {from} עד {to}"),
        (Some(from), None) => println!("פקודות יומן מתאריך {from}"),
        (None, Some(to)) => println!("פקודות יומן עד תאריך {to}"),
        (None, None) => println!("פקודות יומן"),
    }
    if found.is_empty() {
        println!("לא נמצאו פקודות");
    }
    for row in found {
        print_entry(&row.entry, row.id, &row.source);
    }
    Ok(())
}

fn show(book: &BookDb, id: i64) -> Result<(), CliError> {
    let detail = book.entry_detail(id)?;
    print_entry(&detail.entry, detail.id, &detail.source);
    if detail.locks.is_empty() {
        println!("אין נעילות, אפשר לעדכן את הפקודה");
    }
    for lock in detail.locks {
        println!("נעילה: {}", lock.message());
    }
    Ok(())
}

fn print_entry(entry: &JournalEntry, id: i64, source: &EntrySource) {
    let name = source
        .name
        .as_ref()
        .map_or_else(String::new, |name| format!(": {name}"));
    println!(
        "{} | אסמכתא {} מספר {} | {} | {} | מזהה {id} | מקור {}{name}",
        entry.date,
        entry.reference,
        entry.number,
        entry.status.label(),
        entry.description,
        source.kind.label(),
    );
    for line in &entry.lines {
        println!(
            "    {} | {} {}",
            line.account,
            line.side.label(),
            format_agorot(line.amount),
        );
    }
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
        value_date: None,
        second_reference: None,
        sort_code: None,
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
        JournalCommand::Reverse(args) => reverse(&book, args)?,
        JournalCommand::Correct(args) => correct(&book, args)?,
        JournalCommand::List(args) => list(&book, args)?,
        JournalCommand::Show { id } => show(&book, id)?,
        JournalCommand::Delete { id, reason } => {
            book.delete_entry_draft(id, &reason)?;
            println!("הטיוטה נמחקה");
        }
        JournalCommand::Release { ids } => {
            println!("נקלטו {} טיוטות", book.post_drafts(&ids)?);
        }
    }
    Ok(())
}

impl From<zip::result::ZipError> for CliError {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::InvalidPassword => Self::ProtectedDamaged,
            error => Self::Zip(error),
        }
    }
}
