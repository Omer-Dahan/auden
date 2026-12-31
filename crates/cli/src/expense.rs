//! The `auden expense` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::expense::{ExpenseContent, ExpenseLine, ExpenseTarget, LABEL, vat_on};
use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::tax_allocation::ConfirmationNumber;
use auden_store::{BookDb, BusinessDb, ExpenseEdit, Signature, StoreError};
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ExpenseCommand {
    /// קליטת חשבונית הוצאה של ספק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense add --supplier <מספר כרטיס> \
                          --number <מספר> --date <תאריך> --line <שורה> [אפשרויות]"
    )]
    Add(AddArgs),
    /// עדכון חשבונית הוצאה שלא נסגרה בתשלום
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense edit --invoice <מספר> --user <שם> \
                          --reason <סיבה> [אפשרויות]"
    )]
    Edit(EditArgs),
    /// הזנה או תיקון של מספר ההקצאה מהספק, גם אחרי תשלום או סגירת שנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense allocation --invoice <מספר> \
                          --number <מספר הקצאה>"
    )]
    Allocation {
        /// מספר חשבונית ההוצאה בספר
        #[arg(long, value_name = "מספר")]
        invoice: u32,
        /// מספר ההקצאה, 9 ספרות לפחות
        #[arg(long, value_name = "מספר הקצאה")]
        number: String,
    },
    /// חשבוניות ההוצאה בתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense list --from <תאריך> --to <תאריך>"
    )]
    List {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// חשבונות הספקים ומע"מ התשומות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> expense accounts [--payable <חשבון>] \
                          [--vat-input <חשבון>]"
    )]
    Accounts {
        /// חשבון ספקים
        #[arg(long, value_name = "חשבון")]
        payable: Option<u32>,
        /// חשבון מע"מ תשומות
        #[arg(long, value_name = "חשבון")]
        vat_input: Option<u32>,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// מספר כרטיס הספק
    #[arg(long, value_name = "מספר כרטיס")]
    supplier: i64,
    /// מספר החשבונית של הספק
    #[arg(long, value_name = "מספר")]
    number: String,
    /// תאריך החשבונית (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// תאריך פירעון (ברירת מחדל: לפי ימי האשראי בכרטיס הספק)
    #[arg(long, value_name = "תאריך")]
    due: Option<String>,
    /// תיאור|סכום לפני מע"מ|חשבון (או מיון:קוד), ואפשר להוסיף |שיעור מע"מ|סכום מע"מ
    #[arg(long = "line", value_name = "שורה", required = true)]
    lines: Vec<String>,
    /// קובץ סרוק של החשבונית
    #[arg(long, value_name = "קובץ")]
    scan: Option<String>,
    /// מספר ההקצאה שמופיע בחשבונית
    #[arg(long, value_name = "מספר הקצאה")]
    allocation: Option<String>,
}

#[derive(Args)]
pub struct EditArgs {
    /// מספר חשבונית ההוצאה בספר
    #[arg(long, value_name = "מספר")]
    invoice: u32,
    /// כרטיס ספק חדש
    #[arg(long, value_name = "מספר כרטיס")]
    supplier: Option<i64>,
    /// מספר החשבונית של הספק
    #[arg(long, value_name = "מספר")]
    number: Option<String>,
    /// תאריך החשבונית (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: Option<String>,
    /// תאריך פירעון
    #[arg(long, value_name = "תאריך")]
    due: Option<String>,
    /// שורה כמו ב-add. שורות חדשות מחליפות את כל שורות החשבונית
    #[arg(long = "line", value_name = "שורה")]
    lines: Vec<String>,
    /// שם המשתמש המעדכן
    #[arg(long, value_name = "שם")]
    user: String,
    /// סיבת העדכון
    #[arg(long, value_name = "סיבה")]
    reason: String,
}

fn edit(book: &BookDb, args: EditArgs) -> Result<(), CliError> {
    let rate = book.settings()?.vat_rate;
    let lines: Vec<ExpenseLine> = args
        .lines
        .iter()
        .map(|text| parse_line(text, rate))
        .collect::<Result<_, _>>()?;
    let changes = ExpenseEdit {
        supplier: args.supplier,
        supplier_number: args.number,
        date: args.date.as_deref().map(parse_date).transpose()?,
        due: args.due.as_deref().map(parse_date).transpose()?,
        lines: (!lines.is_empty()).then_some(lines),
    };
    let by = Signature {
        user: &args.user,
        reason: &args.reason,
    };
    let invoice = book.edit_expense_invoice(args.invoice, &changes, by)?;
    println!(
        "{LABEL} {} שמורה, סה\"כ {}",
        invoice.number,
        format_agorot(invoice.totals.total),
    );
    Ok(())
}

fn parse_line(text: &str, book_rate: u32) -> Result<ExpenseLine, CliError> {
    let invalid = || CliError::ExpenseLine(text.to_owned());
    let fields: Vec<&str> = text.split('|').map(str::trim).collect();
    let (&[description, amount, target], rest) = fields.split_first_chunk().ok_or_else(invalid)?;
    if rest.len() > 2 {
        return Err(invalid());
    }
    let target = match target.strip_prefix("מיון:") {
        Some(code) => ExpenseTarget::SortCode(code.trim().parse().map_err(|_| invalid())?),
        None => ExpenseTarget::Account(target.parse().map_err(|_| invalid())?),
    };
    let amount = parse_agorot(amount)?;
    let vat_rate = match rest.first() {
        Some(rate) => crate::doc::parse_rate(rate)?,
        None => book_rate,
    };
    let vat = match rest.get(1) {
        Some(vat) => parse_agorot(vat)?,
        None => vat_on(amount, vat_rate).map_err(StoreError::from)?,
    };
    Ok(ExpenseLine {
        description: description.to_owned(),
        target,
        amount,
        vat_rate,
        vat,
    })
}

pub fn run(command: ExpenseCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        ExpenseCommand::Add(args) => add(&book, args),
        ExpenseCommand::Edit(args) => edit(&book, args),
        ExpenseCommand::Allocation { invoice, number } => {
            let number = ConfirmationNumber::parse(&number)?;
            book.set_expense_allocation(invoice, &number)?;
            println!("מספר ההקצאה של {LABEL} {invoice} נשמר: {}", number.as_str());
            Ok(())
        }
        ExpenseCommand::List { from, to } => list(&book, &from, &to),
        ExpenseCommand::Accounts { payable, vat_input } => accounts(&book, payable, vat_input),
    }
}

fn add(book: &BookDb, args: AddArgs) -> Result<(), CliError> {
    // The book's rate, not the rate the business charges: an exempt dealer still pays VAT.
    let rate = book.settings()?.vat_rate;
    let content = ExpenseContent {
        supplier: args.supplier,
        supplier_number: args.number,
        date: parse_date(&args.date)?,
        due: args.due.as_deref().map(parse_date).transpose()?,
        scan_path: args.scan,
        lines: args
            .lines
            .iter()
            .map(|text| parse_line(text, rate))
            .collect::<Result<_, _>>()?,
    };
    let allocation = args
        .allocation
        .as_deref()
        .map(ConfirmationNumber::parse)
        .transpose()?;
    let invoice = book.add_numbered_expense_invoice(&content, allocation.as_ref())?;
    println!(
        "נקלטה {LABEL} מספר {}, לפני מע\"מ {}, מע\"מ תשומות {}, סה\"כ {}",
        invoice.number,
        format_agorot(invoice.totals.subtotal),
        format_agorot(invoice.totals.vat),
        format_agorot(invoice.totals.total),
    );
    if invoice.allocation.is_none()
        && book.expense_needs_allocation(content.date, &invoice.totals)?
    {
        println!(
            "שים לב: הסכום מעל הסף ואין מספר הקצאה. אפשר להוסיף אותו אחר כך עם \
             expense allocation --invoice {}",
            invoice.number
        );
    }
    Ok(())
}

fn list(book: &BookDb, from: &str, to: &str) -> Result<(), CliError> {
    let (from, to) = (parse_date(from)?, parse_date(to)?);
    let invoices = book.list_expense_invoices(from, to)?;
    println!("חשבוניות הוצאה לתקופה {from} עד {to}");
    if invoices.is_empty() {
        println!("לא נמצאו חשבוניות");
        return Ok(());
    }
    println!("מספר | תאריך | ספק | מספר אצל הספק | פירעון | לפני מע\"מ | מע\"מ | סה\"כ");
    for invoice in invoices {
        let content = &invoice.content;
        println!(
            "{} | {} | {} | {} | {} | {} | {} | {}",
            invoice.number,
            content.date,
            book.find_customer(content.supplier)?.customer.name,
            content.supplier_number,
            content.due.unwrap_or(content.date),
            format_agorot(invoice.totals.subtotal),
            format_agorot(invoice.totals.vat),
            format_agorot(invoice.totals.total),
        );
        for (line, account) in content.lines.iter().zip(&invoice.accounts) {
            println!(
                "    {} | חשבון {account} | {} | מע\"מ {}",
                line.description,
                format_agorot(line.amount),
                format_agorot(line.vat),
            );
        }
        if let Some(number) = &invoice.allocation {
            println!("    מספר הקצאה: {}", number.as_str());
        }
        if let Some(path) = &content.scan_path {
            println!("    קובץ סרוק: {path}");
        }
    }
    Ok(())
}

fn accounts(book: &BookDb, payable: Option<u32>, vat_input: Option<u32>) -> Result<(), CliError> {
    let mut accounts = book.expense_accounts()?;
    accounts.payable = payable.or(accounts.payable);
    accounts.input_vat = vat_input.or(accounts.input_vat);
    book.save_expense_accounts(&accounts)?;
    let account = |code: Option<u32>| code.map_or("לא הוגדר".to_owned(), |c| c.to_string());
    println!("חשבון ספקים: {}", account(accounts.payable));
    println!("חשבון מע\"מ תשומות: {}", account(accounts.input_vat));
    Ok(())
}
