//! The `auden settings` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::money::format_agorot;
use auden_store::{BookDb, BusinessDb, StoreError};
use clap::{Args, Subcommand};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum SettingsCommand {
    /// הצגת הגדרות הספר
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> settings show"
    )]
    Show,
    /// עדכון הגדרות הספר
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> settings set [אפשרויות]"
    )]
    Set(SetArgs),
}

#[derive(Args)]
pub struct SetArgs {
    /// שיעור מע"מ באחוזים, 0 עד 99
    #[arg(long, value_name = "אחוז")]
    vat_rate: Option<String>,
    /// חודש תחילת שנת המס, 1 עד 12
    #[arg(long, value_name = "חודש")]
    fiscal_start_month: Option<u32>,
    /// שם העסק להדפסה
    #[arg(long, value_name = "שם")]
    print_name: Option<String>,
    /// מספר העסק להדפסה
    #[arg(long, value_name = "מספר")]
    print_number: Option<String>,
    /// כתובת להדפסה
    #[arg(long, value_name = "כתובת")]
    print_address: Option<String>,
    /// טלפון להדפסה
    #[arg(long, value_name = "טלפון")]
    print_phone: Option<String>,
    /// דוא"ל להדפסה
    #[arg(long, value_name = "דואל")]
    print_email: Option<String>,
    /// קוד חשבון לניכוי מס במקור מלקוחות
    #[arg(long, value_name = "קוד")]
    withholding_receivable: Option<u32>,
    /// קוד חשבון לניכוי מס במקור מספקים
    #[arg(long, value_name = "קוד")]
    withholding_payable: Option<u32>,
}

pub fn run(command: SettingsCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    if let SettingsCommand::Set(args) = command {
        set(&book, args)?;
    }
    show(&book)
}

fn set(book: &BookDb, args: SetArgs) -> Result<(), CliError> {
    let mut settings = book.settings()?;
    let mut profile = book.profile()?;
    if let Some(text) = &args.vat_rate {
        settings.vat_rate = crate::doc::parse_rate(text)?;
    }
    if let Some(month) = args.fiscal_start_month {
        profile.fiscal_start_month = month;
    }
    let header = &mut profile.header;
    for (field, value) in [
        (&mut header.name, args.print_name),
        (&mut header.number, args.print_number),
        (&mut header.address, args.print_address),
        (&mut header.phone, args.print_phone),
        (&mut header.email, args.print_email),
    ] {
        if let Some(value) = value {
            *field = value;
        }
    }
    let mut withholding = book.withholding_accounts()?;
    withholding.receivable = args.withholding_receivable.or(withholding.receivable);
    withholding.payable = args.withholding_payable.or(withholding.payable);
    book.save_withholding_accounts(&withholding)?;
    book.save_settings_and_profile(&settings, &profile)?;
    book.record_settings_change(&crate::doc::user(), "settings set")?;
    Ok(())
}

fn show(book: &BookDb) -> Result<(), CliError> {
    let profile = book.profile()?;
    let header = &profile.header;
    println!(
        "שיעור מע\"מ: {}%",
        format_agorot(book.settings()?.vat_rate.into())
    );
    println!("חודש תחילת שנת המס: {}", profile.fiscal_start_month);
    println!("שם להדפסה: {}", header.name);
    println!("מספר להדפסה: {}", header.number);
    println!("כתובת: {}", header.address);
    println!("טלפון: {}", header.phone);
    println!("דוא\"ל: {}", header.email);
    let withholding = book.withholding_accounts()?;
    let code = |account: Option<u32>| account.map_or("-".to_owned(), |code| code.to_string());
    println!(
        "חשבון ניכוי במקור מלקוחות: {}",
        code(withholding.receivable)
    );
    println!("חשבון ניכוי במקור מספקים: {}", code(withholding.payable));
    Ok(())
}
