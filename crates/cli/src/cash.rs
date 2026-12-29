//! The `auden cash` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::cash_book::{CashRow, CashTotals, included_vat, year_summary};
use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BusinessDb, StoreError};
use chrono::Datelike;
use clap::{Args, Subcommand};

use crate::doc::parse_rate;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum CashCommand {
    /// הוספת תנועה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cash add --date <תאריך> --type <סוג> \
                          --amount <סכום> --ref <אסמכתא> [אפשרויות]"
    )]
    Add(AddArgs),
    /// תנועות של שנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cash list --year <שנה>"
    )]
    List {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
    },
    /// סיכום חודשי ושנתי
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> cash summary --year <שנה>"
    )]
    Summary {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// סוג תנועה: הכנסה או הוצאה
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// סכום בשקלים, כולל מע"מ
    #[arg(long, value_name = "סכום")]
    amount: String,
    /// שיעור מע"מ באחוזים. בלעדיו לפי הגדרות הספר
    #[arg(long, value_name = "אחוז")]
    vat_rate: Option<String>,
    /// סכום מע"מ, אם שונה מהמחושב לפי השיעור
    #[arg(long, value_name = "סכום")]
    vat_amount: Option<String>,
    /// ניכוי מס במקור בשקלים
    #[arg(
        long,
        value_name = "סכום",
        default_value = "0",
        hide_default_value = true
    )]
    withholding: String,
    /// אסמכתא
    #[arg(long = "ref", value_name = "אסמכתא")]
    reference: String,
    /// תיאור
    #[arg(
        long,
        value_name = "תיאור",
        default_value = "",
        hide_default_value = true
    )]
    description: String,
}

impl AddArgs {
    fn into_row(self, book_rate: u32) -> Result<CashRow, CliError> {
        let amount = parse_agorot(&self.amount)?;
        let vat_rate = match &self.vat_rate {
            Some(text) => parse_rate(text)?,
            None => book_rate,
        };
        let vat_amount = match &self.vat_amount {
            Some(text) => parse_agorot(text)?,
            None => included_vat(amount, vat_rate)?,
        };
        Ok(CashRow {
            date: parse_date(&self.date)?,
            description: self.description,
            kind: self.kind.parse()?,
            amount,
            vat_rate,
            vat_amount,
            withholding: parse_agorot(&self.withholding)?,
            reference: self.reference,
        })
    }
}

pub fn run(command: CashCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        CashCommand::Add(args) => {
            let id = book.add_cash_row(&args.into_row(book.vat_rate()?)?)?;
            println!("התנועה נקלטה, מספר {id}");
        }
        CashCommand::List { year } => {
            let rows = book.list_cash_rows(year)?;
            println!("ספר תקבולים ותשלומים לשנת {year}");
            if rows.is_empty() {
                println!("לא נמצאו תנועות");
                return Ok(());
            }
            println!(
                "חודש | תאריך | תיאור | סוג | סכום | שיעור מע\"מ | מע\"מ | ניכוי במקור | אסמכתא"
            );
            for row in rows {
                println!(
                    "{} | {} | {} | {} | {} | {}% | {} | {} | {}",
                    row.date.month(),
                    row.date,
                    row.description,
                    row.kind.label(),
                    format_agorot(row.amount),
                    format_agorot(row.vat_rate.into()),
                    format_agorot(row.vat_amount),
                    format_agorot(row.withholding),
                    row.reference,
                );
            }
        }
        CashCommand::Summary { year } => {
            let summary = year_summary(&book.list_cash_rows(year)?, year)?;
            println!("סיכום תקבולים ותשלומים לשנת {year} (בשקלים)");
            println!("חודש | הכנסות | הוצאות | מע\"מ עסקאות | מע\"מ תשומות | נטו ללא מע\"מ");
            for (month, totals) in summary.months {
                print_totals(&format!("{month:02}/{year}"), totals);
            }
            print_totals("סה\"כ שנתי", summary.total);
        }
    }
    Ok(())
}

fn print_totals(period: &str, totals: CashTotals) {
    println!(
        "{period} | {} | {} | {} | {} | {}",
        format_agorot(totals.income),
        format_agorot(totals.expenses),
        format_agorot(totals.vat_collected),
        format_agorot(totals.vat_paid),
        format_agorot(totals.net()),
    );
}
