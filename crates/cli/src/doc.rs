//! The `auden doc` subcommands. They work on the book selected with `--book`.

use std::path::{Path, PathBuf};

use auden_core::credit_note::LABEL;
use auden_core::document::{
    DocumentContent, DocumentKind, DocumentLine, format_quantity, parse_quantity,
};
use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::print::Mark;
use auden_core::search::TextFilter;
use auden_store::{
    Allocation, BookDb, BookSetup, BusinessDb, CloseSource, CreditScope, Document, PrintSource,
    StoreError,
};
use chrono::NaiveDate;
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const SHOW_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum DocCommand {
    /// הפקת מסמך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc add --type <סוג> --date <תאריך> \
                          --customer <מספר כרטיס> --line <תיאור|כמות|מחיר> [אפשרויות]"
    )]
    Add(AddArgs),
    /// המרת הצעת מחיר או הזמנה לחשבונית
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc convert <סוג> <מספר> --to <סוג יעד>"
    )]
    Convert {
        /// סוג מסמך המקור: quote או order
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר מסמך המקור
        #[arg(value_name = "מספר")]
        number: u32,
        /// סוג היעד: invoice או invoice-receipt
        #[arg(long, value_name = "סוג יעד")]
        to: String,
        /// תאריך (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// הפקת חשבונית מתשלום דחוי: חשבונית מס/קבלה על סכום קבלה שלא נוצלה
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc from-payment receipt <מספר>"
    )]
    FromPayment {
        /// סוג התקבול: receipt או קבלה
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר הקבלה
        #[arg(value_name = "מספר")]
        number: u32,
        /// תאריך החשבונית (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// הפקת מסמכים מרוכזת: המרת כמה הצעות מחיר או הזמנות פתוחות
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc batch <סוג> <מספר>... --to <סוג יעד>"
    )]
    Batch {
        /// סוג מסמכי המקור: quote או order
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספרי מסמכי המקור
        #[arg(value_name = "מספר", required = true)]
        numbers: Vec<u32>,
        /// סוג היעד: invoice או invoice-receipt
        #[arg(long, value_name = "סוג יעד")]
        to: String,
        /// תאריך (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// העתקת מסמך, למספר חדש או לטיוטה
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc copy <סוג> <מספר> [--draft]"
    )]
    Copy {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// תאריך ההעתק (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
        /// שמירה כטיוטה בלי מספר
        #[arg(long)]
        draft: bool,
    },
    /// הפקת טיוטה
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc issue <מזהה טיוטה>"
    )]
    Issue {
        /// מזהה הטיוטה
        #[arg(value_name = "מזהה")]
        id: i64,
    },
    /// הדפסת מסמך שהופק לקובצי HTML ו-PDF
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc print <סוג> <מספר> --out <תיקייה> [--copy]"
    )]
    Print {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// תיקייה לשמירת הקבצים
        #[arg(long, value_name = "תיקייה")]
        out: PathBuf,
        /// העתק ולא מקור
        #[arg(long)]
        copy: bool,
    },
    /// עדכון הערה למסמך שהופק
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc note <סוג> <מספר> <הערה>"
    )]
    Note {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// ההערה החדשה
        #[arg(value_name = "הערה")]
        note: String,
    },
    /// דוח מסמכים לפי לקוח, אסמכתא וסכום
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc report --from <תאריך> --to <תאריך> \
                          [--customer <שם>] [--ref <מספר>] [--amount <סכום>]"
    )]
    Report {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
        /// חלק משם הלקוח
        #[arg(long, value_name = "שם")]
        customer: Option<String>,
        /// חלק ממספר המסמך
        #[arg(long = "ref", value_name = "מספר")]
        reference: Option<String>,
        /// הסכום המדויק כולל מע"מ, בשקלים
        #[arg(long, value_name = "סכום")]
        amount: Option<String>,
    },
    /// חשבונית זיכוי, גם לביטול מסמך (זיכוי מלוא היתרה)
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc credit --ref <סוג> <מספר> \
                          --amount <אגורות> --date <תאריך>"
    )]
    Credit {
        /// המסמך המקורי: סוג ומספר
        #[arg(long = "ref", num_args = 2, required = true, value_names = ["סוג", "מספר"])]
        original: Vec<String>,
        /// סכום הזיכוי באגורות, כולל מע"מ
        #[arg(long, value_name = "אגורות")]
        amount: i64,
        /// תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        date: String,
    },
    /// מסמכים מסוג אחד בתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc list --type <סוג> --from <תאריך> \
                          --to <תאריך>"
    )]
    List {
        /// סוג: invoice, invoice-receipt, proforma, delivery, return, quote, order או השם בעברית
        #[arg(long = "type", value_name = "סוג")]
        kind: String,
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// מסמכים פתוחים של לקוח ויתרת הזכות שלו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc open --customer <מספר כרטיס>"
    )]
    Open {
        /// מספר כרטיס הלקוח
        #[arg(long, value_name = "מספר כרטיס")]
        customer: i64,
    },
    /// סגירת מסמכים ידנית כנגד קבלה או חשבונית זיכוי
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc close-manual <סוג> <מספר> \
                          (--receipt <מספר> | --credit <מספר>) --amount <אגורות> --reason <סיבה>"
    )]
    CloseManual {
        #[command(flatten)]
        closing: ClosingArgs,
        /// סכום לסגירה באגורות
        #[arg(long, value_name = "אגורות")]
        amount: i64,
    },
    /// ביטול סגירת מסמכים
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc reopen <סוג> <מספר> \
                          (--receipt <מספר> | --credit <מספר>) --reason <סיבה>"
    )]
    Reopen(ClosingArgs),
    /// ביטול מסמכים. המסמך ומספרו נשארים בספר
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc cancel <סוג> <מספר> --reason <סיבה>"
    )]
    Cancel {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// סיבת הביטול
        #[arg(long, value_name = "סיבה")]
        reason: String,
        /// תאריך הביטול (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// הצגת מסמך
    #[command(
        help_template = SHOW_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc show <סוג> <מספר>"
    )]
    Show {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
    },
    /// שיעור המע"מ והחשבונות לרישום ביומן
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> doc settings [אפשרויות]"
    )]
    Settings(SettingsArgs),
}

#[derive(Args)]
#[group(skip)]
pub struct ClosingArgs {
    /// סוג המסמך: invoice או proforma
    #[arg(value_name = "סוג")]
    kind: String,
    /// מספר המסמך
    #[arg(value_name = "מספר")]
    number: u32,
    /// מספר הקבלה
    #[arg(
        long,
        value_name = "מספר",
        required_unless_present = "credit",
        conflicts_with = "credit"
    )]
    receipt: Option<u32>,
    /// מספר חשבונית הזיכוי
    #[arg(long, value_name = "מספר")]
    credit: Option<u32>,
    /// סיבה, נשמרת ביומן הפעולות
    #[arg(long, value_name = "סיבה")]
    reason: String,
}

impl ClosingArgs {
    fn source(&self) -> CloseSource {
        match (self.receipt, self.credit) {
            (Some(number), _) => CloseSource::Receipt(number),
            // clap requires one of the two.
            (None, number) => CloseSource::CreditNote(number.unwrap_or_default()),
        }
    }
}

#[derive(Args)]
pub struct AddArgs {
    /// סוג: invoice, invoice-receipt, proforma, delivery, return, quote, order, pad-invoice, stock-out, stock-in או השם בעברית
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// תאריך פירעון (YYYY-MM-DD). בלעדיו לפי תנאי התשלום של הלקוח
    #[arg(long, value_name = "תאריך")]
    due: Option<String>,
    /// מספר כרטיס הלקוח
    #[arg(long, value_name = "מספר כרטיס")]
    customer: i64,
    /// שורה: תיאור|כמות|מחיר ליחידה לפני מע"מ, ואפשר |קוד מיון. אפשר לחזור על האפשרות
    #[arg(long = "line", value_name = "שורה")]
    lines: Vec<String>,
    /// מטבע מחירי השורות. ההמרה לשקלים לפי השער של תאריך המסמך
    #[arg(long, value_name = "קוד")]
    currency: Option<String>,
    /// מספר תעודת המשלוח שאליה מפנה תעודת החזרה
    #[arg(long, value_name = "מספר")]
    against: Option<u32>,
    /// מספר החשבונית בפנקס, לסוג pad-invoice
    #[arg(long, value_name = "מספר", conflicts_with = "against")]
    pad_number: Option<u32>,
    /// קוד פרויקט לכל שורות המסמך
    #[arg(long, value_name = "קוד")]
    project: Option<u32>,
    /// הערות
    #[arg(
        long,
        value_name = "הערות",
        default_value = "",
        hide_default_value = true
    )]
    notes: String,
}

#[derive(Args)]
pub struct SettingsArgs {
    /// שיעור מע"מ באחוזים
    #[arg(long, value_name = "אחוז")]
    vat_rate: Option<String>,
    /// חשבון לקוחות
    #[arg(long, value_name = "חשבון")]
    receivable: Option<u32>,
    /// חשבון מע"מ עסקאות
    #[arg(long, value_name = "חשבון")]
    vat_account: Option<u32>,
    /// חשבון הכנסות לשורות בלי קוד מיון
    #[arg(long, value_name = "חשבון")]
    income: Option<u32>,
    /// חשבון קופה (מזומן)
    #[arg(long, value_name = "חשבון")]
    cash: Option<u32>,
    /// חשבון צ'קים
    #[arg(long, value_name = "חשבון")]
    cheques: Option<u32>,
    /// חשבון בנק (העברה בנקאית)
    #[arg(long, value_name = "חשבון")]
    bank: Option<u32>,
    /// חשבון סליקת אשראי
    #[arg(long, value_name = "חשבון")]
    card: Option<u32>,
}

impl AddArgs {
    fn into_content(self) -> Result<DocumentContent, CliError> {
        Ok(DocumentContent {
            kind: self.kind.parse()?,
            date: parse_date(&self.date)?,
            due: self.due.as_deref().map(parse_date).transpose()?,
            customer: self.customer,
            notes: self.notes,
            lines: self
                .lines
                .iter()
                .map(|text| {
                    parse_line(text).map(|line| DocumentLine {
                        project: self.project,
                        ..line
                    })
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

fn parse_line(text: &str) -> Result<DocumentLine, CliError> {
    let invalid = || CliError::DocumentLine(text.to_owned());
    let parts: Vec<&str> = text.split('|').collect();
    let (description, quantity, price, sort_code) = match parts[..] {
        [description, quantity, price] => (description, quantity, price, None),
        [description, quantity, price, code] => (
            description,
            quantity,
            price,
            Some(code.trim().parse().map_err(|_| invalid())?),
        ),
        _ => return Err(invalid()),
    };
    Ok(DocumentLine {
        project: None,
        item: None,
        description: description.to_owned(),
        quantity: parse_quantity(quantity)?,
        unit_price: parse_agorot(price)?,
        sort_code,
    })
}

/// Turns line prices given in a foreign currency into shekels, and notes the rate used.
fn convert_prices(
    book: &BookDb,
    code: &str,
    content: &mut DocumentContent,
) -> Result<(), CliError> {
    let rate = book.exchange_rate(code, content.date)?;
    for line in &mut content.lines {
        line.unit_price = rate.to_agorot(line.unit_price)?;
    }
    let used = format!(
        "המחירים הומרו מ-{} לפי שער {rate}",
        code.trim().to_ascii_uppercase()
    );
    content.notes = if content.notes.is_empty() {
        used
    } else {
        format!("{}; {used}", content.notes)
    };
    Ok(())
}

pub fn run(command: DocCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        DocCommand::Add(args) => {
            let against = args.against;
            if let Some(code) = args.project {
                book.require_active_project(code)?;
            }
            let pad_number = args.pad_number;
            let currency = args.currency.clone();
            let mut content = args.into_content()?;
            if let Some(code) = currency {
                convert_prices(&book, &code, &mut content)?;
            }
            let document = match (against, pad_number) {
                (Some(delivery), _) => book.add_return(&content, delivery)?,
                (None, Some(number)) if content.kind == DocumentKind::PadInvoice => {
                    book.add_pad_invoice(&content, number)?
                }
                (None, Some(_)) => return Err(CliError::PadNumber),
                (None, None) => book.add_issued(&content)?,
            };
            print_issued(&book, &document)?;
        }
        DocCommand::Convert {
            kind,
            number,
            to,
            date,
        } => {
            let date = date_or_today(date)?;
            let document = book.convert_document(kind.parse()?, number, to.parse()?, date)?;
            print_issued(&book, &document)?;
        }
        DocCommand::Batch {
            kind,
            numbers,
            to,
            date,
        } => {
            let kind: DocumentKind = kind.parse()?;
            let sources: Vec<_> = numbers.into_iter().map(|number| (kind, number)).collect();
            let date = date_or_today(date)?;
            for document in book.convert_documents(&sources, to.parse()?, date)? {
                print_issued(&book, &document)?;
            }
        }
        DocCommand::Copy {
            kind,
            number,
            date,
            draft,
        } => {
            let date = date_or_today(date)?;
            let document = book.copy_document(kind.parse()?, number, date, !draft)?;
            if draft {
                println!("נשמרה טיוטה, מזהה {}", document.id);
            } else {
                print_issued(&book, &document)?;
            }
        }
        DocCommand::Issue { id } => print_issued(&book, &book.issue_document(id)?)?,
        DocCommand::Print {
            kind,
            number,
            out,
            copy,
        } => {
            let document = book.find_document(kind.parse()?, number)?;
            let mark = if copy { Mark::Copy } else { Mark::Original };
            let files = book.export_print(PrintSource::Document(document.id), mark, &out)?;
            println!("{}\n{}", files.html.display(), files.pdf.display());
        }
        DocCommand::Note { kind, number, note } => {
            let kind: DocumentKind = kind.parse()?;
            book.update_document_note(kind, number, &note, &user())?;
            println!("עודכנה ההערה: {} מספר {number}", kind.label());
        }
        DocCommand::Report {
            from,
            to,
            customer,
            reference,
            amount,
        } => {
            let filter = TextFilter {
                reference,
                description: customer,
                amount: amount.as_deref().map(parse_agorot).transpose()?,
            };
            report(&book, parse_date(&from)?, parse_date(&to)?, &filter)?;
        }
        DocCommand::FromPayment { kind, number, date } => {
            if kind != "receipt" && kind != "קבלה" {
                return Err(CliError::PaymentType(kind));
            }
            let document = book.invoice_from_payment(number, date_or_today(date)?)?;
            print_issued(&book, &document)?;
        }
        DocCommand::Credit {
            original,
            amount,
            date,
        } => credit(&book, &original, amount, &date)?,
        DocCommand::List { kind, from, to } => {
            let kind: DocumentKind = kind.parse()?;
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let documents = book.list_documents(kind, from, to)?;
            println!("{} לתקופה {from} עד {to}", book.document_type(kind)?.name);
            if documents.is_empty() {
                println!("לא נמצאו מסמכים");
                return Ok(());
            }
            println!("מספר | תאריך | לקוח | לפני מע\"מ | מע\"מ | סה\"כ");
            for document in documents {
                println!(
                    "{} | {} | {} | {} | {} | {}{}{}",
                    document.number.unwrap_or_default(),
                    document.content.date,
                    book.find_customer(document.content.customer)?.customer.name,
                    format_agorot(document.totals.subtotal),
                    format_agorot(document.totals.vat),
                    format_agorot(document.totals.total),
                    if document.is_cancelled() {
                        " | מבוטל"
                    } else {
                        ""
                    },
                    if document.converted_to.is_some() {
                        " | הומר"
                    } else {
                        ""
                    },
                );
            }
        }
        DocCommand::CloseManual { closing, amount } => {
            let allocation = Allocation {
                kind: closing.kind.parse()?,
                number: closing.number,
                amount,
            };
            book.close_manual(allocation, closing.source(), &user(), &closing.reason)?;
            println!(
                "נסגר {} מתוך {} מספר {}",
                format_agorot(amount),
                allocation.kind.label(),
                allocation.number,
            );
        }
        DocCommand::Reopen(closing) => {
            let kind: DocumentKind = closing.kind.parse()?;
            let amount = book.reopen_document(
                kind,
                closing.number,
                closing.source(),
                &user(),
                &closing.reason,
            )?;
            println!(
                "בוטלה סגירה של {} ב{} מספר {}",
                format_agorot(amount),
                kind.label(),
                closing.number,
            );
        }
        DocCommand::Cancel {
            kind,
            number,
            reason,
            date,
        } => {
            let kind: DocumentKind = kind.parse()?;
            let date = date_or_today(date)?;
            book.cancel_document(kind, number, date, &user(), &reason)?;
            println!("בוטל מסמך: {} מספר {number}", kind.label());
        }
        DocCommand::Open { customer } => open(&book, customer)?,
        DocCommand::Show { kind, number } => show(&book, kind.parse()?, number)?,
        DocCommand::Settings(args) => settings(&book, args)?,
    }
    Ok(())
}

pub(crate) fn date_or_today(date: Option<String>) -> Result<NaiveDate, CliError> {
    Ok(match date {
        Some(text) => parse_date(&text)?,
        None => chrono::Local::now().date_naive(),
    })
}

/// The operating system user, recorded in the audit log.
pub(crate) fn user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "לא ידוע".to_owned())
}

fn print_issued(book: &BookDb, document: &Document) -> Result<(), CliError> {
    println!(
        "הופק מסמך: {} מספר {}, סה\"כ {}",
        book.document_type(document.content.kind)?.name,
        document.number.unwrap_or_default(),
        format_agorot(document.totals.total),
    );
    Ok(())
}

fn show(book: &BookDb, kind: DocumentKind, number: u32) -> Result<(), CliError> {
    let document = book.find_document(kind, number)?;
    let content = &document.content;
    println!("{} מספר {number}", book.document_type(kind)?.name);
    if let Some((source, number)) = document.source {
        println!("מסמך מקור: {} מספר {number}", source.label());
    }
    if let Some((target, number)) = document.converted_to {
        println!("הומר ל: {} מספר {number}", target.label());
    }
    if let Some(receipt) = book.payment_receipt(&document)? {
        println!("הופקה מקבלה: {receipt}");
    }
    println!("תאריך: {}", content.date);
    if let Some(due) = content.due {
        println!("תאריך פירעון: {due}");
    }
    println!(
        "לקוח: {}",
        book.find_customer(content.customer)?.customer.name
    );
    println!("הערות: {}", content.notes);
    println!("תיאור | כמות | מחיר ליחידה | סה\"כ");
    for line in &content.lines {
        println!(
            "{} | {} | {} | {}",
            line.description,
            format_quantity(line.quantity),
            format_agorot(line.unit_price),
            format_agorot(line.total()?),
        );
    }
    println!("לפני מע\"מ: {}", format_agorot(document.totals.subtotal));
    println!(
        "מע\"מ {}%: {}",
        format_agorot(document.vat_rate.into()),
        format_agorot(document.totals.vat),
    );
    println!("סה\"כ: {}", format_agorot(document.totals.total));
    if document.credited > 0 {
        println!("זוכה: {}", format_agorot(document.credited));
    }
    if document.is_cancelled() {
        println!("מצב: מבוטל");
    }
    Ok(())
}

fn credit(book: &BookDb, original: &[String], amount: i64, date: &str) -> Result<(), CliError> {
    // clap guarantees exactly two values.
    let kind: DocumentKind = original[0].parse()?;
    let number = original[1]
        .parse()
        .map_err(|_| CliError::DocumentNumber(original[1].clone()))?;
    let document = book.find_document(kind, number)?;
    let note = book.add_credit_note(&document, parse_date(date)?, CreditScope::Amount(amount))?;
    println!(
        "הופקה {LABEL} מספר {} עבור {} {number}, סה\"כ {}",
        note.number,
        kind.label(),
        format_agorot(note.amount),
    );
    Ok(())
}

fn report(
    book: &BookDb,
    from: NaiveDate,
    to: NaiveDate,
    filter: &TextFilter,
) -> Result<(), CliError> {
    let rows = book.documents_report(from, to, filter)?;
    println!("דוח מסמכים לתקופה {from} עד {to}");
    if rows.is_empty() {
        println!("לא נמצאו מסמכים");
        return Ok(());
    }
    println!("תאריך | סוג | אסמכתא | לקוח | סה\"כ");
    for row in rows {
        println!(
            "{} | {} | {} | {} | {}{}",
            row.date,
            book.document_type(row.kind)?.name,
            row.number,
            row.customer,
            format_agorot(row.total),
            if row.cancelled { " | מבוטל" } else { "" },
        );
    }
    Ok(())
}

/// There is no period: the balances are as of all the receipts recorded so far.
fn open(book: &BookDb, customer: i64) -> Result<(), CliError> {
    let name = book.find_customer(customer)?.customer.name;
    let documents = book.open_documents(customer)?;
    println!("מסמכים פתוחים של {name}, לפי כל הקבלות שנקלטו");
    if documents.is_empty() {
        println!("לא נמצאו מסמכים פתוחים");
    } else {
        println!("סוג | מספר | תאריך | סה\"כ | יתרה פתוחה");
        for document in documents {
            println!(
                "{} | {} | {} | {} | {}",
                document.kind.label(),
                document.number,
                document.date,
                format_agorot(document.total),
                format_agorot(document.balance),
            );
        }
    }
    let credit = book.customer_credit(customer)?;
    println!("יתרת זכות: {}", format_agorot(credit));
    Ok(())
}

/// A percent such as `17.5` in basis points.
pub(crate) fn parse_rate(text: &str) -> Result<u32, CliError> {
    // Percent with two decimals reads exactly like shekels and agorot.
    parse_agorot(text)
        .ok()
        .and_then(|rate| u32::try_from(rate).ok())
        .ok_or_else(|| CliError::VatRate(text.to_owned()))
}

/// Changes the given settings, if any, and prints all of them.
fn settings(book: &BookDb, args: SettingsArgs) -> Result<(), CliError> {
    let mut setup = book.setup()?;
    if let Some(text) = &args.vat_rate {
        setup.settings.vat_rate = parse_rate(text)?;
    }
    let settings = &mut setup.settings;
    settings.receivable_account = args.receivable.or(settings.receivable_account);
    settings.vat_account = args.vat_account.or(settings.vat_account);
    settings.income_account = args.income.or(settings.income_account);
    let payments = &mut setup.payments;
    payments.cash = args.cash.or(payments.cash);
    payments.cheque = args.cheques.or(payments.cheque);
    payments.bank = args.bank.or(payments.bank);
    payments.card = args.card.or(payments.card);
    book.save_setup(&setup)?;
    let BookSetup {
        settings, payments, ..
    } = setup;
    let account = |code: Option<u32>| code.map_or("לא הוגדר".to_owned(), |c| c.to_string());
    println!("שיעור מע\"מ: {}%", format_agorot(settings.vat_rate.into()));
    println!("חשבון לקוחות: {}", account(settings.receivable_account));
    println!("חשבון מע\"מ עסקאות: {}", account(settings.vat_account));
    println!("חשבון הכנסות: {}", account(settings.income_account));
    println!("חשבון קופה: {}", account(payments.cash));
    println!("חשבון צ'קים: {}", account(payments.cheque));
    println!("חשבון בנק: {}", account(payments.bank));
    println!("חשבון סליקת אשראי: {}", account(payments.card));
    Ok(())
}
