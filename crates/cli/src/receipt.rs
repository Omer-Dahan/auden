//! The `auden receipt` subcommands. They work on the book selected with `--book`.

use std::path::{Path, PathBuf};

use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::print::Mark;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{
    Allocation, BookDb, BusinessDb, CodeList, DonationContent, DonationError, PrintSource,
    RegisterCode, StoreError,
};
use clap::{Args, Subcommand, ValueEnum};

use crate::doc::{date_or_today, user};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ReceiptCommand {
    /// הפקת קבלה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt add --date <תאריך> \
                          --customer <מספר כרטיס> --pay <אמצעי|סכום> [אפשרויות]"
    )]
    Add(AddArgs),
    /// הדפסת קבלה לקובצי HTML ו-PDF
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt print <מספר> --out <תיקייה> \
                          [--copy | --draft]"
    )]
    Print {
        /// מספר הקבלה
        #[arg(value_name = "מספר")]
        number: u32,
        /// תיקייה לשמירת הקבצים
        #[arg(long, value_name = "תיקייה")]
        out: PathBuf,
        /// העתק ולא מקור
        #[arg(long, conflicts_with = "draft")]
        copy: bool,
        /// טיוטה, גם לקבלת תרומה שעוד לא דווחה
        #[arg(long)]
        draft: bool,
    },
    /// ביטול קבלה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt cancel receipt <מספר> \
                          --reason <סיבה> [--date <תאריך>]"
    )]
    Cancel(CancelArgs),
    /// קבלות בתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt list --from <תאריך> --to <תאריך>"
    )]
    List {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// העתקת קבלה: קבלה חדשה עם אותן שורות תשלום, בלי לסגור מסמכים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt copy <מספר> [--date <תאריך>]"
    )]
    Copy {
        /// מספר הקבלה להעתקה
        #[arg(value_name = "מספר")]
        number: u32,
        /// תאריך הקבלה החדשה (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// דוח קבלות עם סיכומים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt report --from <תאריך> --to <תאריך> \
                          [--customer <מספר כרטיס>]"
    )]
    Report {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
        /// קבלות של לקוח אחד בלבד
        #[arg(long, value_name = "מספר כרטיס")]
        customer: Option<i64>,
    },
    /// ריכוז תרומות שנתי לפי תורם, עם פירוט הקבלות ומכתב לתורם
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt donations --year <שנה> \
                          [--customer <מספר כרטיס>] [--letter <תיקייה>]"
    )]
    Donations {
        /// שנת המס. שיק דחוי שייך לשנת הפירעון שלו
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// תורם אחד בלבד
        #[arg(long, value_name = "מספר כרטיס")]
        customer: Option<i64>,
        /// תיקייה לשמירת מכתב לכל תורם, בקובצי HTML ו-PDF
        #[arg(long, value_name = "תיקייה")]
        letter: Option<PathBuf>,
    },
    /// הגדרות קופה: סוגי קבלה, הפקדה ותקבול וקודי בנק
    #[command(subcommand)]
    Settings(SettingsCommand),
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ListArg {
    /// סוגי קבלה
    ReceiptType,
    /// סוגי הפקדה
    DepositType,
    /// קודי בנק
    Bank,
    /// סוגי תקבול
    PaymentType,
}

impl From<ListArg> for CodeList {
    fn from(list: ListArg) -> Self {
        match list {
            ListArg::ReceiptType => Self::ReceiptType,
            ListArg::DepositType => Self::DepositType,
            ListArg::Bank => Self::Bank,
            ListArg::PaymentType => Self::PaymentType,
        }
    }
}

#[derive(Subcommand)]
pub enum SettingsCommand {
    /// הוספה או עדכון של קוד
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt settings set <טבלה> <קוד> <שם> \
                          [--section46] [--donation]"
    )]
    Set {
        /// טבלה
        #[arg(value_name = "טבלה")]
        list: ListArg,
        /// מספר הקוד
        #[arg(value_name = "קוד")]
        code: u32,
        /// שם
        #[arg(value_name = "שם")]
        name: String,
        /// סוג קבלה של תרומות (סעיף 46)
        #[arg(long)]
        section46: bool,
        /// סוג קבלה של תרומות ללא אישור סעיף 46
        #[arg(long)]
        donation: bool,
    },
    /// ביטול שורה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt settings remove <טבלה> <קוד>"
    )]
    Remove {
        /// טבלה
        #[arg(value_name = "טבלה")]
        list: ListArg,
        /// מספר הקוד
        #[arg(value_name = "קוד")]
        code: u32,
    },
    /// הצגת טבלה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt settings list <טבלה>"
    )]
    List {
        /// טבלה
        #[arg(value_name = "טבלה")]
        list: ListArg,
    },
    /// תוקף אישור סעיף 46 של המוסד
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> receipt settings section46-until <תאריך>"
    )]
    Section46Until {
        /// תאריך (YYYY-MM-DD)
        #[arg(value_name = "תאריך")]
        date: String,
    },
}

#[derive(Args)]
pub struct CancelArgs {
    /// receipt (קבלה)
    #[arg(value_name = "סוג", value_parser = ["receipt", "קבלה"])]
    kind: String,
    /// מספר הקבלה
    #[arg(value_name = "מספר")]
    number: u32,
    /// סיבת הביטול
    #[arg(long, value_name = "סיבה")]
    reason: String,
    /// תאריך הביטול (YYYY-MM-DD), ברירת המחדל היום
    #[arg(long, value_name = "תאריך")]
    date: Option<String>,
}

#[derive(Args)]
pub struct AddArgs {
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// מספר כרטיס הלקוח
    #[arg(long, value_name = "מספר כרטיס")]
    customer: i64,
    /// תשלום: cash|סכום, transfer|סכום, card|סכום או cheque|סכום|בנק|סניף|מספר|תאריך פירעון
    #[arg(long = "pay", value_name = "תשלום")]
    payments: Vec<String>,
    /// סגירת מסמך: סוג|מספר|סכום, אפשר לחזור על האפשרות
    #[arg(long = "close", value_name = "סגירה")]
    closings: Vec<String>,
    /// סוג קבלה מהגדרות הקופה
    #[arg(long = "type", value_name = "קוד")]
    receipt_type: Option<u32>,
    /// הערות
    #[arg(
        long,
        value_name = "הערות",
        default_value = "",
        hide_default_value = true
    )]
    notes: String,
}

fn parse_payment(text: &str) -> Result<Payment, CliError> {
    let invalid = || CliError::PaymentLine(text.to_owned());
    let parts: Vec<&str> = text.split('|').map(str::trim).collect();
    let (method, amount) = match parts[..] {
        ["cash" | "מזומן", amount] => (PaymentMethod::Cash, amount),
        ["transfer" | "העברה", amount] => (PaymentMethod::BankTransfer, amount),
        ["card" | "אשראי", amount] => (PaymentMethod::CreditCard, amount),
        ["cheque" | "צ'ק", amount, bank, branch, number, due] => {
            let cheque = Cheque {
                bank: bank.parse().map_err(|_| invalid())?,
                branch: branch.parse().map_err(|_| invalid())?,
                number: number.parse().map_err(|_| invalid())?,
                due: parse_date(due)?,
            };
            (PaymentMethod::Cheque(cheque), amount)
        }
        _ => return Err(invalid()),
    };
    Ok(Payment {
        method,
        amount: parse_agorot(amount)?,
    })
}

fn parse_closing(text: &str) -> Result<Allocation, CliError> {
    let invalid = || CliError::ClosingLine(text.to_owned());
    let parts: Vec<&str> = text.split('|').map(str::trim).collect();
    let [kind, number, amount] = parts[..] else {
        return Err(invalid());
    };
    Ok(Allocation {
        kind: kind.parse()?,
        number: number.parse().map_err(|_| invalid())?,
        amount: parse_agorot(amount)?,
    })
}

fn add_donation(
    book: &BookDb,
    content: ReceiptContent,
    receipt_type: u32,
    closings: &[Allocation],
) -> Result<(), CliError> {
    if !closings.is_empty() {
        return Err(StoreError::from(DonationError::Closing).into());
    }
    let receipts = book.add_donation(&DonationContent {
        receipt: content,
        receipt_type,
        identity: None,
        purpose: String::new(),
    })?;
    for receipt in receipts {
        println!(
            "הופקה קבלת תרומה מספר {}, סה\"כ {}",
            receipt.number,
            format_agorot(receipt.total),
        );
    }
    Ok(())
}

pub fn run(command: ReceiptCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        ReceiptCommand::Add(args) => {
            let content = ReceiptContent {
                date: parse_date(&args.date)?,
                customer: args.customer,
                notes: args.notes,
                payments: args
                    .payments
                    .iter()
                    .map(|text| parse_payment(text))
                    .collect::<Result<_, _>>()?,
            };
            let closings = args
                .closings
                .iter()
                .map(|text| parse_closing(text))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(code) = args.receipt_type
                && book.is_donation_type(code)?
            {
                return add_donation(&book, content, code, &closings);
            }
            let receipt = book.add_typed_receipt(&content, &closings, args.receipt_type)?;
            println!(
                "הופקה קבלה מספר {}, סה\"כ {}, יתרת זכות {}",
                receipt.number,
                format_agorot(receipt.total),
                format_agorot(receipt.unallocated),
            );
            if receipt.withheld > 0 {
                println!("מס שנוכה במקור: {}", format_agorot(receipt.withheld));
            }
        }
        ReceiptCommand::Print {
            number,
            out,
            copy,
            draft,
        } => {
            let mark = match (copy, draft) {
                (true, _) => Mark::Copy,
                (_, true) => Mark::Draft,
                _ => Mark::Original,
            };
            let files = book.export_print(PrintSource::Receipt(number), mark, &out)?;
            println!("{}\n{}", files.html.display(), files.pdf.display());
        }
        ReceiptCommand::Cancel(args) => {
            // The parser lets only the one receipt type through.
            let CancelArgs {
                kind: _,
                number,
                reason,
                date,
            } = args;
            book.cancel_receipt(number, date_or_today(date)?, &user(), &reason)?;
            println!("קבלה {number} בוטלה");
        }
        ReceiptCommand::List { from, to } => {
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let receipts = book.list_receipts(from, to)?;
            println!("קבלות לתקופה {from} עד {to}");
            if receipts.is_empty() {
                println!("לא נמצאו קבלות");
                return Ok(());
            }
            println!("מספר | תאריך | לקוח | אמצעי תשלום | סה\"כ | לא מוקצה");
            for receipt in receipts {
                let mut payments: Vec<String> =
                    receipt.content.payments.iter().map(describe).collect();
                if receipt.withheld > 0 {
                    payments.push(format!("ניכוי במקור: {}", format_agorot(receipt.withheld)));
                }
                println!(
                    "{} | {} | {} | {} | {} | {}{}",
                    receipt.number,
                    receipt.content.date,
                    book.find_customer(receipt.content.customer)?.customer.name,
                    payments.join(", "),
                    format_agorot(receipt.total),
                    format_agorot(receipt.unallocated),
                    if receipt.cancelled_on.is_some() {
                        " | מבוטלת"
                    } else {
                        ""
                    },
                );
            }
        }
        ReceiptCommand::Copy { number, date } => {
            let receipt = book.copy_receipt(number, date_or_today(date)?)?;
            println!(
                "קבלה {number} הועתקה לקבלה {}, סה\"כ {}",
                receipt.number,
                format_agorot(receipt.total),
            );
        }
        ReceiptCommand::Report { from, to, customer } => {
            report(&book, &from, &to, customer)?;
        }
        ReceiptCommand::Donations {
            year,
            customer,
            letter,
        } => donations(&book, year, customer, letter.as_deref())?,
        ReceiptCommand::Settings(command) => settings(&book, command)?,
    }
    Ok(())
}

fn report(book: &BookDb, from: &str, to: &str, customer: Option<i64>) -> Result<(), CliError> {
    let (from, to) = (parse_date(from)?, parse_date(to)?);
    let mut receipts = book.list_receipts(from, to)?;
    if let Some(customer) = customer {
        book.find_customer(customer)?;
        receipts.retain(|r| r.content.customer == customer);
    }
    println!("דוח קבלות לתקופה {from} עד {to}");
    println!("מספר | תאריך | שם לקוח | סכום");
    let (mut count, mut total) = (0, 0);
    for receipt in receipts {
        let cancelled = receipt.cancelled_on.is_some();
        println!(
            "{} | {} | {} | {}{}",
            receipt.number,
            receipt.content.date,
            book.find_customer(receipt.content.customer)?.customer.name,
            format_agorot(receipt.total),
            if cancelled { " | מבוטלת" } else { "" },
        );
        if !cancelled {
            count += 1;
            total += receipt.total;
        }
    }
    println!("קבלות: {count}, סה\"כ {}", format_agorot(total));
    Ok(())
}

fn donations(
    book: &BookDb,
    year: i32,
    customer: Option<i64>,
    letter: Option<&Path>,
) -> Result<(), CliError> {
    if let Some(customer) = customer {
        book.find_customer(customer)?;
    }
    let donors = book.donor_summaries(year, customer)?;
    println!("ריכוז תרומות לשנת המס {year}");
    if let Some(until) = book.section46_until()? {
        println!("אישור סעיף 46 בתוקף עד {until}");
    }
    println!("קבלה | תאריך | אמצעי תשלום | מספר דיווח | סעיף 46 | סכום");
    for donor in &donors {
        println!(
            "תורם: {} | כרטיס {} | מספר זהות {}",
            donor.name,
            donor.customer,
            donor.id_number.as_deref().unwrap_or("-"),
        );
        for line in &donor.lines {
            println!(
                "{} | {} | {} | {} | {} | {}",
                line.receipt,
                line.date,
                line.methods,
                line.report_text(),
                line.approval_text(),
                format_agorot(line.amount),
            );
        }
        println!("סה\"כ לתורם {}", format_agorot(donor.total()));
    }
    println!(
        "תורמים: {}, סה\"כ תרומות {}, מזה לפי סעיף 46 {}",
        donors.len(),
        format_agorot(donors.iter().map(|d| d.total()).sum()),
        format_agorot(donors.iter().map(|d| d.approved_total()).sum()),
    );
    if let Some(folder) = letter {
        for donor in &donors {
            let source = PrintSource::DonorSummary {
                customer: donor.customer,
                year,
            };
            let files = book.export_print(source, Mark::Letter, folder)?;
            println!("{}\n{}", files.html.display(), files.pdf.display());
        }
    }
    Ok(())
}

fn settings(book: &BookDb, command: SettingsCommand) -> Result<(), CliError> {
    match command {
        SettingsCommand::Set {
            list,
            code,
            name,
            section46,
            donation,
        } => {
            let row = RegisterCode {
                code,
                name,
                section46,
                donation,
            };
            book.save_register_code(list.into(), &row)?;
            println!("קוד {code} נשמר");
        }
        SettingsCommand::Remove { list, code } => {
            book.remove_register_code(list.into(), code)?;
            println!("קוד {code} נמחק");
        }
        SettingsCommand::List { list } => {
            let list = CodeList::from(list);
            println!("{}", list.label());
            for row in book.register_codes(list)? {
                let mark = if row.section46 { " | סעיף 46" } else { "" };
                let donation = if row.donation { " | תרומה" } else { "" };
                println!("{} | {}{mark}{donation}", row.code, row.name);
            }
        }
        SettingsCommand::Section46Until { date } => {
            let date = parse_date(&date)?;
            book.save_section46_until(date)?;
            println!("אישור סעיף 46 בתוקף עד {date}");
        }
    }
    Ok(())
}

fn describe(payment: &Payment) -> String {
    let label = payment.method.label();
    let amount = format_agorot(payment.amount);
    match payment.method {
        PaymentMethod::Cheque(c) => format!(
            "{label} {} בנק {} סניף {} פירעון {}: {amount}",
            c.number, c.bank, c.branch, c.due
        ),
        _ => format!("{label}: {amount}"),
    }
}
