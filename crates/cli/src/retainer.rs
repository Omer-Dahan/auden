//! The `auden retainer` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::retainer::Retainer;
use auden_store::{BookDb, BusinessDb, StoreError};
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum RetainerCommand {
    /// הגדרת חיוב תקופתי קבוע ללקוח
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> retainer add --customer <מספר כרטיס> \
                          --amount <סכום> --description <תיאור> --day <יום> --from <תאריך> \
                          [אפשרויות]"
    )]
    Add(AddArgs),
    /// הריטיינרים, או החשבוניות שהופקו מהם
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> retainer list [--invoices]"
    )]
    List {
        /// דוח החשבוניות שהופקו
        #[arg(long)]
        invoices: bool,
    },
    /// הפקת החיוב התקופתי לחודש
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> retainer run --year <שנה> --month <חודש>"
    )]
    Run {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חודש (1-12)
        #[arg(long, value_name = "חודש")]
        month: u32,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// מספר כרטיס הלקוח
    #[arg(long, value_name = "מספר כרטיס")]
    customer: i64,
    /// סכום לפני מע"מ
    #[arg(long, value_name = "סכום")]
    amount: String,
    /// חיוב ללא מע"מ
    #[arg(long)]
    no_vat: bool,
    /// תיאור השורה בחשבונית
    #[arg(long, value_name = "תיאור")]
    description: String,
    /// מספר פריט
    #[arg(long, value_name = "מספר")]
    item: Option<u32>,
    /// יום החיוב בחודש (1-31)
    #[arg(long, value_name = "יום")]
    day: u32,
    /// פעיל מתאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    from: String,
    /// פעיל עד תאריך (ברירת מחדל: ללא סיום)
    #[arg(long, value_name = "תאריך")]
    to: Option<String>,
}

pub fn run(command: RetainerCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        RetainerCommand::Add(args) => add(&book, args),
        RetainerCommand::List { invoices: false } => list(&book),
        RetainerCommand::List { invoices: true } => list_invoices(&book),
        RetainerCommand::Run { year, month } => generate(&book, year, month),
    }
}

fn add(book: &BookDb, args: AddArgs) -> Result<(), CliError> {
    let id = book.add_retainer(&Retainer {
        customer: args.customer,
        amount: parse_agorot(&args.amount)?,
        vat_applies: !args.no_vat,
        description: args.description,
        item: args.item,
        day: args.day,
        from: parse_date(&args.from)?,
        to: args.to.as_deref().map(parse_date).transpose()?,
    })?;
    println!("נוסף ריטיינר מספר {id}");
    Ok(())
}

fn list(book: &BookDb) -> Result<(), CliError> {
    let cards = book.list_retainers()?;
    if cards.is_empty() {
        println!("לא הוגדרו ריטיינרים");
        return Ok(());
    }
    println!("מספר | לקוח | תיאור | פריט | סכום | מע\"מ | יום | מתאריך | עד תאריך");
    for card in cards {
        let retainer = card.retainer;
        println!(
            "{} | {} | {} | {} | {} | {} | {} | {} | {}",
            card.id,
            book.find_customer(retainer.customer)?.customer.name,
            retainer.description,
            retainer
                .item
                .map_or("-".to_owned(), |item| item.to_string()),
            format_agorot(retainer.amount),
            if retainer.vat_applies { "כן" } else { "לא" },
            retainer.day,
            retainer.from,
            retainer.to.map_or("-".to_owned(), |to| to.to_string()),
        );
    }
    Ok(())
}

fn list_invoices(book: &BookDb) -> Result<(), CliError> {
    let charges = book.list_retainer_charges()?;
    if charges.is_empty() {
        println!("לא הופקו חשבוניות מריטיינרים");
        return Ok(());
    }
    println!("חודש | ריטיינר | חשבונית מס | תאריך | לקוח | לפני מע\"מ | מע\"מ | סה\"כ");
    for charge in charges {
        let invoice = charge.invoice;
        println!(
            "{:02}/{} | {} | {} | {} | {} | {} | {} | {}{}",
            charge.month,
            charge.year,
            charge.retainer,
            invoice.number.unwrap_or_default(),
            invoice.content.date,
            book.find_customer(invoice.content.customer)?.customer.name,
            format_agorot(invoice.totals.subtotal),
            format_agorot(invoice.totals.vat),
            format_agorot(invoice.totals.total),
            if invoice.is_cancelled() {
                " | מבוטלת"
            } else {
                ""
            },
        );
    }
    Ok(())
}

fn generate(book: &BookDb, year: i32, month: u32) -> Result<(), CliError> {
    let invoices = book.run_retainers(year, month)?;
    if invoices.is_empty() {
        println!("אין חיובים להפקה לחודש {month:02}/{year}");
        return Ok(());
    }
    println!("הופקו {} חשבוניות לחודש {month:02}/{year}", invoices.len());
    for invoice in invoices {
        println!(
            "{} מספר {} | {} | {} | {}",
            invoice.content.kind.label(),
            invoice.number.unwrap_or_default(),
            invoice.content.date,
            book.find_customer(invoice.content.customer)?.customer.name,
            format_agorot(invoice.totals.total),
        );
    }
    Ok(())
}
