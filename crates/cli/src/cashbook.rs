//! The `auden cashbook` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::cash_register::{RegisterError, RegisterFilter, RegisterLine};
use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::receipt::PaymentMethod;
use auden_store::{BusinessDb, CashEdit, StoreError};
use clap::{Args, Subcommand};

use crate::deposit::parse_bank_account;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum CashbookCommand {
    /// ספר קופה לפי תאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cashbook list [אפשרויות]"
    )]
    List(ListArgs),
    /// איתור תנועות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cashbook find [--cheque <מספר>] \
                          [--amount <סכום>] [--customer <מספר או שם>]"
    )]
    Find {
        /// מספר צ'ק
        #[arg(long, value_name = "מספר")]
        cheque: Option<u64>,
        /// סכום בשקלים
        #[arg(long, value_name = "סכום")]
        amount: Option<String>,
        /// מספר כרטיס לקוח או חלק משמו
        #[arg(long, value_name = "לקוח")]
        customer: Option<String>,
    },
    /// תיקון פרטי תנועה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cashbook edit <מזהה שורה> --user <שם> \
                          [אפשרויות]"
    )]
    Edit(EditArgs),
}

#[derive(Args)]
pub struct ListArgs {
    /// אמצעי תשלום: cash, cheque, transfer, card
    #[arg(long, value_name = "אמצעי", value_parser = ["cash", "cheque", "transfer", "card"])]
    method: Option<String>,
    /// מספר בנק של צ'ק או של הפקדה
    #[arg(long, value_name = "בנק")]
    bank: Option<u32>,
    /// מספר כרטיס לקוח
    #[arg(long, value_name = "מספר")]
    customer: Option<i64>,
    /// מסכום (שקלים)
    #[arg(long, value_name = "סכום")]
    min: Option<String>,
    /// עד סכום (שקלים)
    #[arg(long, value_name = "סכום")]
    max: Option<String>,
    /// מתאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    from: Option<String>,
    /// עד תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    to: Option<String>,
}

#[derive(Args)]
pub struct EditArgs {
    /// מזהה השורה, כפי שמוצג בספר הקופה
    #[arg(value_name = "מזהה שורה")]
    id: String,
    /// שם המשתמש
    #[arg(long, value_name = "שם")]
    user: String,
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: Option<String>,
    /// אסמכתא
    #[arg(long = "ref", value_name = "אסמכתא")]
    reference: Option<String>,
    /// הערות
    #[arg(long, value_name = "הערות")]
    notes: Option<String>,
    /// סכום בשקלים (שורת קבלה)
    #[arg(long, value_name = "סכום")]
    amount: Option<String>,
    /// אמצעי תשלום: cash, transfer, card (שורת קבלה)
    #[arg(long, value_name = "אמצעי", value_parser = ["cash", "transfer", "card"])]
    method: Option<String>,
    /// בנק|סניף|מספר חשבון (שורת הפקדה)
    #[arg(long, value_name = "חשבון בנק")]
    account: Option<String>,
}

pub fn run(command: CashbookCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        CashbookCommand::List(args) => {
            let filter = RegisterFilter {
                method: args.method,
                bank: args.bank,
                customer: args.customer,
                min_amount: args.min.as_deref().map(parse_agorot).transpose()?,
                max_amount: args.max.as_deref().map(parse_agorot).transpose()?,
                from: args.from.as_deref().map(parse_date).transpose()?,
                to: args.to.as_deref().map(parse_date).transpose()?,
                ..RegisterFilter::default()
            };
            let bound = |date: Option<chrono::NaiveDate>, open: &str| {
                date.map_or_else(|| open.to_owned(), |date| date.to_string())
            };
            println!(
                "ספר קופה לתקופה {} עד {}",
                bound(filter.from, "תחילת הספר"),
                bound(filter.to, "סוף הספר"),
            );
            print_lines(&book.cash_register(&filter)?);
        }
        CashbookCommand::Find {
            cheque,
            amount,
            customer,
        } => {
            if cheque.is_none() && amount.is_none() && customer.is_none() {
                return Err(StoreError::from(RegisterError::NoSearchTerm).into());
            }
            let amount = amount.as_deref().map(parse_agorot).transpose()?;
            let (customer, customer_name) = match customer {
                Some(text) => match text.trim().parse() {
                    Ok(number) => (Some(number), None),
                    Err(_) => (None, Some(text)),
                },
                None => (None, None),
            };
            let filter = RegisterFilter {
                cheque,
                min_amount: amount,
                max_amount: amount,
                customer,
                customer_name,
                ..RegisterFilter::default()
            };
            println!("איתור תנועות בכל תקופת הספר");
            print_lines(&book.cash_register(&filter)?);
        }
        CashbookCommand::Edit(args) => {
            let edit = CashEdit {
                date: args.date.as_deref().map(parse_date).transpose()?,
                reference: args.reference,
                notes: args.notes,
                amount: args.amount.as_deref().map(parse_agorot).transpose()?,
                method: args.method.as_deref().map(|code| match code {
                    "cash" => PaymentMethod::Cash,
                    "transfer" => PaymentMethod::BankTransfer,
                    // The parser allows only one other value.
                    _ => PaymentMethod::CreditCard,
                }),
                bank_account: args
                    .account
                    .as_deref()
                    .map(parse_bank_account)
                    .transpose()?,
            };
            let id = args.id.parse().map_err(StoreError::from)?;
            let line = book.edit_cash_line(id, &edit, &args.user)?;
            println!("התנועה עודכנה");
            print_lines(&[line]);
        }
    }
    Ok(())
}

fn print_lines(lines: &[RegisterLine]) {
    if lines.is_empty() {
        println!("לא נמצאו תנועות");
        return;
    }
    println!("מזהה | תאריך | סוג | מספר | אמצעי | סכום | לקוח | צ'ק | בנק | אסמכתא | הערות");
    for line in lines {
        let cheque_bank = match line.method {
            PaymentMethod::Cheque(cheque) => Some(cheque.bank),
            _ => None,
        };
        let bank = line.deposit_bank.or(cheque_bank);
        println!(
            "{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {}",
            line.id,
            line.date,
            line.id.source.label(),
            line.number,
            line.method.label(),
            format_agorot(line.amount),
            line.customer_name,
            line.cheque_number()
                .map(|n| n.to_string())
                .unwrap_or_default(),
            bank.map(|n| n.to_string()).unwrap_or_default(),
            line.reference,
            line.notes,
        );
    }
}
