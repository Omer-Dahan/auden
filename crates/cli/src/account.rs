//! The `auden account` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::account::{Account, AccountType};
use auden_core::money::parse_agorot;
use auden_core::vat::{SortCode, VatClass, VatError};
use auden_store::{BusinessDb, StoreError};
use clap::{Args, Subcommand};

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum AccountCommand {
    /// הוספת חשבון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> account add --code <קוד> --name <שם> --type <סוג> [אפשרויות]"
    )]
    Add(AddArgs),
    /// תרשים החשבונות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> account list"
    )]
    List,
    /// הגדרת קוד מיון וסיווג המע"מ שלו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> account sort-code --code <קוד> --name <שם> --class <סיווג> [--rate <אחוז>]"
    )]
    SortCode(SortCodeArgs),
}

#[derive(Args)]
pub struct SortCodeArgs {
    /// קוד מיון
    #[arg(long, value_name = "קוד")]
    pub(crate) code: u32,
    /// שם
    #[arg(long, value_name = "שם")]
    name: String,
    /// סיווג: חייבות, פטורות, תשומות, תשומות-ציוד, לא-בדוח
    #[arg(long, value_name = "סיווג")]
    class: String,
    /// שיעור מע"מ באחוזים. בלעדיו: לפי הגדרות הספר בחייבות ובתשומות, אחרת 0
    #[arg(long, value_name = "אחוז")]
    rate: Option<String>,
}

impl SortCodeArgs {
    pub(crate) fn into_sort_code(self, book_rate: u32) -> Result<SortCode, VatError> {
        let class: VatClass = self.class.parse()?;
        let vat_rate = match &self.rate {
            // Two decimal places of a percent are exactly basis points.
            Some(text) => parse_agorot(text)
                .ok()
                .and_then(|rate| u32::try_from(rate).ok())
                .ok_or(VatError::InvalidRate)?,
            None if class.is_taxed() => book_rate,
            None => 0,
        };
        Ok(SortCode {
            code: self.code,
            name: self.name,
            class,
            vat_rate,
        })
    }
}

#[derive(Args)]
pub struct AddArgs {
    /// קוד חשבון
    #[arg(long, value_name = "קוד")]
    code: u32,
    /// שם החשבון
    #[arg(long, value_name = "שם")]
    name: String,
    /// סוג: נכס, התחייבות, הון, הכנסה, הוצאה
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// צד: חובה, זכות (ברירת המחדל לפי סוג החשבון)
    #[arg(long, value_name = "צד")]
    side: Option<String>,
    /// קוד מיון
    #[arg(long, value_name = "קוד")]
    sort_code: Option<u32>,
    /// קוד מע"מ
    #[arg(long, value_name = "קוד")]
    vat_code: Option<u32>,
    /// סעיף דוח: 1 נכסים, 2 התחייבויות, 3 הון, 4-7 רווח והפסד
    #[arg(
        long,
        value_name = "סעיף",
        default_value = "",
        hide_default_value = true
    )]
    report_section: String,
}

impl AddArgs {
    fn into_account(self) -> Result<Account, StoreError> {
        let kind: AccountType = self.kind.parse()?;
        let side = self.side.map(|value| value.parse()).transpose()?;
        Ok(Account {
            code: self.code,
            name: self.name,
            side: side.unwrap_or_else(|| kind.normal_side()),
            kind,
            sort_code: self.sort_code,
            vat_code: self.vat_code,
            report_section: self.report_section,
        })
    }
}

pub fn run(command: AccountCommand, db_path: &Path, business: &str) -> Result<(), StoreError> {
    let book = BusinessDb::open(db_path)?.open_book(&business.parse()?)?;
    match command {
        AccountCommand::Add(args) => {
            let account = args.into_account()?;
            book.add_account(&account)?;
            println!("החשבון {} נוסף", account.code);
        }
        AccountCommand::SortCode(args) => {
            let sort_code = args.into_sort_code(book.vat_rate()?)?;
            book.add_sort_code(&sort_code)?;
            println!("קוד המיון {} נוסף", sort_code.code);
        }
        AccountCommand::List => {
            let accounts = book.list_accounts()?;
            if accounts.is_empty() {
                println!("לא נמצאו חשבונות");
            }
            let optional = |code: Option<u32>| code.map_or_else(String::new, |c| c.to_string());
            for account in accounts {
                println!(
                    "{} | {} | {} | {} | מיון: {} | מע\"מ: {} | סעיף: {}",
                    account.code,
                    account.name,
                    account.kind.label(),
                    account.side.label(),
                    optional(account.sort_code),
                    optional(account.vat_code),
                    account.report_section,
                );
            }
        }
    }
    Ok(())
}
