//! The `auden receipt` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_store::{Allocation, BusinessDb, StoreError};
use clap::{Args, Subcommand};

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
            let receipt = book.add_receipt(&content, &closings)?;
            println!(
                "הופקה קבלה מספר {}, סה\"כ {}, יתרת זכות {}",
                receipt.number,
                format_agorot(receipt.total),
                format_agorot(receipt.unallocated),
            );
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
                let payments: Vec<String> = receipt.content.payments.iter().map(describe).collect();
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
