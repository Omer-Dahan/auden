//! The `auden deposit` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::deposit::DepositKind;
use auden_core::journal::parse_date;
use auden_core::money::format_agorot;
use auden_store::{
    AdminError, BankAccount, BookDb, BusinessDb, Deposit, ReceiptLineRef, StoreError,
};
use clap::{Args, Subcommand};

use crate::doc::{date_or_today, user};
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum DepositCommand {
    /// הוספת חשבון בנק של העסק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit bank --account <בנק|סניף|מספר> \
                          --ledger <קוד חשבון>"
    )]
    Bank {
        /// בנק|סניף|מספר חשבון
        #[arg(long, value_name = "חשבון בנק")]
        account: String,
        /// חשבון הנהלת החשבונות של הבנק
        #[arg(long, value_name = "קוד חשבון")]
        ledger: u32,
    },
    /// הפקדה חדשה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit add --type <סוג> --date <תאריך> \
                          --account <בנק|סניף|מספר> --line <קבלה|שורה>"
    )]
    Add(AddArgs),
    /// ביטול הפקדה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit cancel <מספר> --reason <סיבה> \
                          [--type <סוג>] [--date <תאריך>]"
    )]
    Cancel {
        /// מספר ההפקדה
        #[arg(value_name = "מספר")]
        number: u32,
        /// סיבת הביטול
        #[arg(long, value_name = "סיבה")]
        reason: String,
        /// cash או cheque, חובה כשהמספר קיים בשני הסוגים
        #[arg(long = "type", value_name = "סוג")]
        kind: Option<String>,
        /// תאריך הביטול (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
    },
    /// הפקדות בתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit list --from <תאריך> --to <תאריך>"
    )]
    List {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// העתקת הפקדה: הפקדה חדשה עם אותן שורות, אחרי שהמקורית בוטלה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit copy <מספר> [--type <סוג>] \
                          [--date <תאריך>] [--account <בנק|סניף|מספר>]"
    )]
    Copy {
        /// מספר ההפקדה להעתקה
        #[arg(value_name = "מספר")]
        number: u32,
        /// cash או cheque, חובה כשהמספר קיים בשני הסוגים
        #[arg(long = "type", value_name = "סוג")]
        kind: Option<String>,
        /// תאריך ההפקדה החדשה (YYYY-MM-DD), ברירת המחדל היום
        #[arg(long, value_name = "תאריך")]
        date: Option<String>,
        /// חשבון בנק אחר, ברירת המחדל זה של המקור
        #[arg(long, value_name = "חשבון בנק")]
        account: Option<String>,
    },
    /// דוח הפקדות עם סיכום
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit report --from <תאריך> --to <תאריך> \
                          [--type <סוג>]"
    )]
    Report {
        /// מתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        from: String,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
        /// cash או cheque, בלעדיו שני הסוגים
        #[arg(long = "type", value_name = "סוג")]
        kind: Option<String>,
    },
    /// פרטי הפקדה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> deposit show <מספר> [--type <סוג>]"
    )]
    Show {
        /// מספר ההפקדה
        #[arg(value_name = "מספר")]
        number: u32,
        /// cash או cheque, בלעדיו מוצגים שני הסוגים
        #[arg(long = "type", value_name = "סוג")]
        kind: Option<String>,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// cash (מזומן) או cheque (צ'קים)
    #[arg(long = "type", value_name = "סוג")]
    kind: String,
    /// תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    date: String,
    /// בנק|סניף|מספר חשבון
    #[arg(long, value_name = "חשבון בנק")]
    account: String,
    /// שורת תשלום: מספר קבלה|מספר שורה בקבלה, אפשר לחזור על האפשרות
    #[arg(long = "line", value_name = "שורה")]
    lines: Vec<String>,
}

pub(crate) fn parse_bank_account(text: &str) -> Result<BankAccount, CliError> {
    let invalid = || CliError::BankAccountText(text.to_owned());
    let parts: Vec<&str> = text.split('|').map(str::trim).collect();
    let [bank, branch, number] = parts[..] else {
        return Err(invalid());
    };
    Ok(BankAccount {
        bank: bank.parse().map_err(|_| invalid())?,
        branch: branch.parse().map_err(|_| invalid())?,
        number: number.parse().map_err(|_| invalid())?,
    })
}

fn parse_line(text: &str) -> Result<ReceiptLineRef, CliError> {
    let invalid = || CliError::DepositLine(text.to_owned());
    let (receipt, line) = text.split_once('|').ok_or_else(invalid)?;
    Ok(ReceiptLineRef {
        receipt: receipt.trim().parse().map_err(|_| invalid())?,
        line: line.trim().parse().map_err(|_| invalid())?,
    })
}

pub fn run(command: DepositCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        DepositCommand::Bank { account, ledger } => {
            book.add_bank_account(parse_bank_account(&account)?, ledger)?;
            println!("חשבון הבנק נוסף");
        }
        DepositCommand::Add(args) => {
            let lines = args
                .lines
                .iter()
                .map(|text| parse_line(text))
                .collect::<Result<Vec<_>, _>>()?;
            let deposit = book.add_deposit(
                args.kind.parse()?,
                parse_date(&args.date)?,
                parse_bank_account(&args.account)?,
                &lines,
            )?;
            println!("נרשמה {}", summary(&deposit));
        }
        DepositCommand::List { from, to } => {
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let deposits = book.list_deposits(from, to)?;
            println!("הפקדות לתקופה {from} עד {to}");
            if deposits.is_empty() {
                println!("לא נמצאו הפקדות");
                return Ok(());
            }
            for deposit in deposits {
                println!("{}", summary(&deposit));
            }
        }
        DepositCommand::Copy {
            number,
            kind,
            date,
            account,
        } => {
            let [original] = &find(&book, number, kind)?[..] else {
                return Err(StoreError::from(AdminError::AmbiguousDeposit(number)).into());
            };
            let account = account.as_deref().map(parse_bank_account).transpose()?;
            let deposit =
                book.copy_deposit(original.kind, number, date_or_today(date)?, account)?;
            println!("נרשמה {}", summary(&deposit));
        }
        DepositCommand::Report { from, to, kind } => {
            let (from, to) = (parse_date(&from)?, parse_date(&to)?);
            let kind: Option<DepositKind> = kind.map(|text| text.parse()).transpose()?;
            let mut deposits = book.list_deposits(from, to)?;
            deposits.retain(|d| kind.is_none_or(|kind| d.kind == kind));
            println!("דוח הפקדות לתקופה {from} עד {to}");
            println!("אסמכתא | מספר | תאריך | סכום");
            let (mut count, mut total) = (0, 0);
            for deposit in deposits {
                let cancelled = deposit.cancelled_on.is_some();
                println!(
                    "הפקדת {} | {} | {} | {}{}",
                    deposit.kind.label(),
                    deposit.number,
                    deposit.date,
                    format_agorot(deposit.total),
                    if cancelled { " | מבוטלת" } else { "" },
                );
                if !cancelled {
                    count += 1;
                    total += deposit.total;
                }
            }
            println!("הפקדות: {count}, סה\"כ {}", format_agorot(total));
        }
        DepositCommand::Show { number, kind } => {
            for deposit in find(&book, number, kind)? {
                println!("{}", summary(&deposit));
                println!("קבלה | שורה | סכום");
                for line in &deposit.lines {
                    println!(
                        "{} | {} | {}",
                        line.source.receipt,
                        line.source.line,
                        format_agorot(line.amount),
                    );
                }
            }
        }
        DepositCommand::Cancel {
            number,
            reason,
            kind,
            date,
        } => {
            let [deposit] = &find(&book, number, kind)?[..] else {
                return Err(StoreError::from(AdminError::AmbiguousDeposit(number)).into());
            };
            let date = date_or_today(date)?;
            book.cancel_deposit(deposit.kind, number, date, &user(), &reason)?;
            println!("הפקדת {} {number} בוטלה", deposit.kind.label());
        }
    }
    Ok(())
}

/// The deposits under the number, of the given type or of both. Finding none is an error.
fn find(book: &BookDb, number: u32, kind: Option<String>) -> Result<Vec<Deposit>, CliError> {
    let kinds = match kind {
        Some(kind) => vec![kind.parse()?],
        None => vec![DepositKind::Cash, DepositKind::Cheque],
    };
    let mut found = Vec::new();
    for kind in kinds {
        match book.deposit(kind, number) {
            Ok(deposit) => found.push(deposit),
            Err(StoreError::DepositNotFound(_)) => {}
            Err(err) => return Err(err.into()),
        }
    }
    if found.is_empty() {
        return Err(StoreError::DepositNotFound(number).into());
    }
    Ok(found)
}

fn summary(deposit: &Deposit) -> String {
    let bank = deposit.bank_account;
    format!(
        "הפקדת {} {} מתאריך {} לבנק {} סניף {} חשבון {}, סה\"כ {}, מצב {}{}",
        deposit.kind.label(),
        deposit.number,
        deposit.date,
        bank.bank,
        bank.branch,
        bank.number,
        format_agorot(deposit.total),
        deposit.status.label(),
        if deposit.cancelled_on.is_some() {
            ", מבוטלת"
        } else {
            ""
        },
    )
}
