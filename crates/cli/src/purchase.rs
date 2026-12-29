//! The `auden self-invoice` and `auden import-decl` subcommands. They work on the book
//! selected with `--book`.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BookDb, BusinessDb, ImportDeclaration, Purchase, SelfInvoice, StoreError};
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum SelfInvoiceCommand {
    /// קליטת חשבונית עצמית על רכישה מספק בחו"ל
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> self-invoice add --supplier <מספר כרטיס> \
                          --date <תאריך> --amount <סכום> --account <חשבון>"
    )]
    Add(SelfInvoiceArgs),
}

#[derive(Args)]
pub struct SelfInvoiceArgs {
    /// מספר כרטיס הספק
    #[arg(long, value_name = "מספר כרטיס")]
    supplier: i64,
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// סכום לפני מע"מ
    #[arg(long, value_name = "סכום")]
    amount: String,
    /// חשבון ההוצאה
    #[arg(long, value_name = "חשבון")]
    account: u32,
}

#[derive(Subcommand)]
pub enum ImportDeclCommand {
    /// קליטת רשימון יבוא
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> import-decl add --customs-number <מספר> \
                          --date <תאריך> --supplier <מספר כרטיס> --goods <סכום> --vat <סכום> \
                          --account <חשבון> [--expenses <סכום>]"
    )]
    Add(ImportDeclArgs),
}

#[derive(Args)]
pub struct ImportDeclArgs {
    /// מספר הרשימון במכס
    #[arg(long, value_name = "מספר")]
    customs_number: String,
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// מספר כרטיס הספק
    #[arg(long, value_name = "מספר כרטיס")]
    supplier: i64,
    /// ערך הטובין
    #[arg(long, value_name = "סכום")]
    goods: String,
    /// מע"מ על היבוא
    #[arg(long, value_name = "סכום")]
    vat: String,
    /// הוצאות יבוא החייבות במע"מ
    #[arg(long, value_name = "סכום", default_value = "0")]
    expenses: String,
    /// חשבון ההוצאה
    #[arg(long, value_name = "חשבון")]
    account: u32,
}

fn open(db_path: &Path, business: &str) -> Result<BookDb, CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    Ok(BusinessDb::open(db_path)?.open_book(&number)?)
}

pub fn run_self_invoice(
    command: SelfInvoiceCommand,
    db_path: &Path,
    business: &str,
) -> Result<(), CliError> {
    let SelfInvoiceCommand::Add(args) = command;
    let invoice = SelfInvoice {
        supplier: args.supplier,
        date: parse_date(&args.date)?,
        amount: parse_agorot(&args.amount)?,
        account: args.account,
    };
    print_saved(&open(db_path, business)?.add_self_invoice(&invoice)?);
    Ok(())
}

pub fn run_import_decl(
    command: ImportDeclCommand,
    db_path: &Path,
    business: &str,
) -> Result<(), CliError> {
    let ImportDeclCommand::Add(args) = command;
    let declaration = ImportDeclaration {
        customs_number: args.customs_number,
        date: parse_date(&args.date)?,
        supplier: args.supplier,
        account: args.account,
        goods: parse_agorot(&args.goods)?,
        vat: parse_agorot(&args.vat)?,
        expenses: parse_agorot(&args.expenses)?,
    };
    print_saved(&open(db_path, business)?.add_import_declaration(&declaration)?);
    Ok(())
}

fn print_saved(purchase: &Purchase) {
    println!(
        "נקלט מסמך {} מספר {}, לפני מע\"מ {}, מע\"מ {}, סה\"כ {}",
        purchase.kind.label(),
        purchase.number,
        format_agorot(purchase.goods + purchase.expenses),
        format_agorot(purchase.vat),
        format_agorot(purchase.total),
    );
}
