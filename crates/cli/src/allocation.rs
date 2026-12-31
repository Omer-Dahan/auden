//! The `auden allocation` subcommands: the allocation numbers of the tax authority. They work on
//! the book selected with `--book`.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::tax_allocation::{AllocationStatus, ConfirmationNumber, Decision, Threshold};
use auden_store::{BusinessDb, StoreError};
use clap::Subcommand;

use crate::journal::CliError;

const DOCUMENT_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";
const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum AllocationCommand {
    /// חשבוניות ומצב מספר ההקצאה שלהן, הממתינות תחילה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation list"
    )]
    List,
    /// מצב מספר ההקצאה של חשבונית
    #[command(
        help_template = DOCUMENT_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation show <סוג> <מספר>"
    )]
    Show {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
    },
    /// הזנה או תיקון של מספר הקצאה שהתקבל ידנית
    #[command(
        help_template = DOCUMENT_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation set <סוג> <מספר> <מספר הקצאה>"
    )]
    Set {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// מספר ההקצאה, 9 עד 30 ספרות
        #[arg(value_name = "מספר הקצאה")]
        confirmation: String,
    },
    /// רישום החלטה אחרי סירוב, שכבר דווחה לרשות. cancel ו-reverse מבטלים את החשבונית
    #[command(
        help_template = DOCUMENT_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation decide <סוג> <מספר> \
                          --choice <החלטה> --reason <סיבה> [--user <שם>]"
    )]
    Decide {
        /// סוג המסמך
        #[arg(value_name = "סוג")]
        kind: String,
        /// מספר המסמך
        #[arg(value_name = "מספר")]
        number: u32,
        /// cancel (ביטול), continue (המשך בלי מספר), reverse (היפוך חיוב) או hearing (שימוע)
        #[arg(
            long,
            value_name = "החלטה",
            value_parser = ["cancel", "continue", "reverse", "hearing"]
        )]
        choice: String,
        /// סיבת ההחלטה
        #[arg(long, value_name = "סיבה")]
        reason: String,
        /// שם המשתמש. בלעדיו שם המשתמש של המערכת
        #[arg(long, value_name = "שם")]
        user: Option<String>,
    },
    /// הספים לפי תאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation thresholds"
    )]
    Thresholds,
    /// הוספה או החלפה של הסף מתאריך מסוים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> allocation set-threshold --from <תאריך> \
                          --amount <סכום>"
    )]
    SetThreshold {
        /// תאריך התחולה (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// הסכום לפני מע"מ בשקלים, מעליו נדרש מספר
        #[arg(long, value_name = "סכום")]
        amount: String,
    },
}

pub fn run(command: AllocationCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let business = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&business)?;
    match command {
        AllocationCommand::List => {
            let entries = book.allocations()?;
            let listed = entries
                .iter()
                .filter(|entry| entry.allocation.status != AllocationStatus::NotRequired);
            for entry in listed {
                println!(
                    "{} {}\t{}\t{}",
                    entry.kind.label(),
                    entry.number,
                    entry.date,
                    entry.allocation.status.label()
                );
            }
        }
        AllocationCommand::Show { kind, number } => {
            let document = book.find_document(kind.parse()?, number)?;
            println!("{} {number}", document.content.kind.label());
            let Some(allocation) = book.tax_allocation(document.id)? else {
                println!("לא נבדק");
                return Ok(());
            };
            println!("{}", allocation.status.label());
            if let Some(confirmation) = &allocation.confirmation_number {
                println!("מספר הקצאה: {}", confirmation.as_str());
            }
            if let Some(decision) = allocation.decision {
                println!("החלטה: {}", decision.code());
            }
        }
        AllocationCommand::Set {
            kind,
            number,
            confirmation,
        } => {
            let document = book.find_document(kind.parse()?, number)?;
            let confirmation = ConfirmationNumber::parse(&confirmation)?;
            book.set_allocation_number(document.id, &confirmation)?;
            println!("נשמר מספר הקצאה {}", confirmation.as_str());
        }
        AllocationCommand::Decide {
            kind,
            number,
            choice,
            reason,
            user,
        } => {
            let document = book.find_document(kind.parse()?, number)?;
            let decision: Decision = choice.parse()?;
            let user = user
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_default();
            book.record_decision(document.id, decision, &user, &reason)?;
            println!("ההחלטה נרשמה: {}", decision.code());
            match decision {
                Decision::Cancel => println!("המסמך בוטל"),
                Decision::Reverse => {
                    println!("המסמך בוטל. יש להפיק במקומו חשבונית במע\"מ 0");
                }
                Decision::Continue | Decision::Hearing => {}
            }
        }
        AllocationCommand::Thresholds => {
            for threshold in book.thresholds()? {
                println!("{}\t{}", threshold.from, format_agorot(threshold.amount));
            }
        }
        AllocationCommand::SetThreshold { from, amount } => {
            let threshold = Threshold {
                from: parse_date(&from)?,
                amount: parse_agorot(&amount)?,
            };
            book.set_threshold(threshold)?;
            println!(
                "מתאריך {} הסף הוא {}",
                threshold.from,
                format_agorot(threshold.amount)
            );
        }
    }
    Ok(())
}
