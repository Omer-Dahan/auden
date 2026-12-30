//! The `auden card` subcommands: matching the lines of one card against each other. They work
//! on the book selected with `--book`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use auden_core::card_match::{
    CardLine, CardMatchError, DEFAULT_WINDOW_DAYS, LineId, card_state, check_group,
};
use auden_core::journal::{EntryStatus, parse_date};
use auden_core::money::format_agorot;
use auden_store::{BookDb, BusinessDb, StoreError};
use chrono::NaiveDate;
use clap::Subcommand;

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const ARGUMENTS_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum CardCommand {
    /// שורות הכרטיס ומצב ההתאמה שלהן
    #[command(
        help_template = ARGUMENTS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card lines <חשבון> [--open] [--to <תאריך>]"
    )]
    Lines {
        /// קוד החשבון
        #[arg(value_name = "חשבון")]
        account: u32,
        /// רק שורות פקודה פתוחה שאינן מותאמות
        #[arg(long)]
        open: bool,
        /// עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: Option<String>,
    },
    /// התאמת שורות של אותו כרטיס זו מול זו
    #[command(
        help_template = ARGUMENTS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card match <חשבון> --line <שורה> --line <שורה> \
                          [--user <שם>]"
    )]
    Match {
        /// קוד החשבון
        #[arg(value_name = "חשבון")]
        account: u32,
        /// שורת יומן בתבנית j12.1. יש לחזור על האפשרות לכל שורה
        #[arg(long = "line", value_name = "שורה", required = true)]
        lines: Vec<String>,
        /// שם המשתמש. בלעדיו שם המשתמש של המערכת
        #[arg(long, value_name = "שם")]
        user: Option<String>,
    },
    /// הצעת התאמות אוטומטית. בלי --apply לא נרשם דבר
    #[command(
        help_template = ARGUMENTS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card auto <חשבון> [--days <ימים>] [--apply] \
                          [--user <שם>]"
    )]
    Auto {
        /// קוד החשבון
        #[arg(value_name = "חשבון")]
        account: u32,
        /// המרחק הגדול ביותר בימים בין תאריכי השורות
        #[arg(
            long,
            value_name = "ימים",
            default_value_t = DEFAULT_WINDOW_DAYS,
            hide_default_value = true
        )]
        days: u32,
        /// רישום ההתאמות המוצעות
        #[arg(long)]
        apply: bool,
        /// שם המשתמש. בלעדיו שם המשתמש של המערכת
        #[arg(long, value_name = "שם")]
        user: Option<String>,
    },
    /// ביטול התאמה
    #[command(
        help_template = ARGUMENTS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card unmatch <מספר> [--reason <סיבה>] \
                          [--user <שם>]"
    )]
    Unmatch {
        /// מספר ההתאמה
        #[arg(value_name = "מספר")]
        number: i64,
        /// סיבת הביטול, חובה כשיש בהתאמה שורה מתקופה סגורה
        #[arg(
            long,
            value_name = "סיבה",
            default_value = "",
            hide_default_value = true
        )]
        reason: String,
        /// שם המשתמש. בלעדיו שם המשתמש של המערכת
        #[arg(long, value_name = "שם")]
        user: Option<String>,
    },
    /// בקרת תקינות: התאמות שאינן עומדות בכללים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> card check"
    )]
    Check,
}

pub fn run(command: CardCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        CardCommand::Lines { account, open, to } => {
            let to = to.as_deref().map(parse_date).transpose()?;
            lines(&book, account, open, to.unwrap_or(NaiveDate::MAX))?;
        }
        CardCommand::Match {
            account,
            lines,
            user,
        } => {
            let ids = lines
                .iter()
                .map(|text| line_id(text).ok_or_else(|| CliError::CardLineText(text.clone())))
                .collect::<Result<Vec<_>, _>>()?;
            let card: BTreeSet<LineId> = book
                .card_lines(account)?
                .into_iter()
                .map(|line| line.id)
                .collect();
            if let Some(&line) = ids.iter().find(|id| !card.contains(id)) {
                return Err(CliError::CardLineAccount { line, account });
            }
            let id = book.match_card_lines(&ids, &acting(user))?;
            println!("נרשמה התאמה מספר {id}");
        }
        CardCommand::Auto {
            account,
            days,
            apply,
            user,
        } => auto(&book, account, days, apply.then(|| acting(user)))?,
        CardCommand::Unmatch {
            number,
            reason,
            user,
        } => {
            book.unmatch_card_lines(number, &acting(user), &reason)?;
            println!("התאמה מספר {number} בוטלה");
        }
        CardCommand::Check => check(&book)?,
    }
    Ok(())
}

fn acting(user: Option<String>) -> String {
    user.or_else(|| std::env::var("USER").ok())
        .unwrap_or_default()
}

fn line_id(text: &str) -> Option<LineId> {
    let (entry, line) = text.strip_prefix('j')?.split_once('.')?;
    Some(LineId {
        entry: entry.parse().ok()?,
        line: line.parse().ok()?,
    })
}

/// A match counts only when all of its lines are dated up to `to`.
fn lines(book: &BookDb, account: u32, open: bool, to: NaiveDate) -> Result<(), CliError> {
    let lines = book.card_lines(account)?;
    let groups = book.card_matches(account)?;
    let state = card_state(account, &lines, &groups, to)?;
    let matched: BTreeMap<LineId, i64> = groups
        .iter()
        .filter(|group| state.groups.contains(&group.id))
        .flat_map(|group| group.lines.iter().map(|&line| (line, group.id)))
        .collect();
    let shown: Vec<&CardLine> = if open {
        state.unmatched.iter().collect()
    } else {
        lines.iter().filter(|line| line.date <= to).collect()
    };
    if shown.is_empty() {
        println!("לא נמצאו שורות");
    }
    for line in shown {
        let status = match matched.get(&line.id) {
            Some(id) => format!("התאמה {id}"),
            None if line.status == EntryStatus::Draft => line.status.label().to_owned(),
            None => "לא מותאמת".to_owned(),
        };
        println!(
            "{} | {} | {} | {} | {status}",
            line.id,
            line.date,
            line.side.label(),
            format_agorot(line.amount),
        );
    }
    Ok(())
}

/// Applies the proposals when `user` is given, and otherwise only shows them.
fn auto(book: &BookDb, account: u32, days: u32, user: Option<String>) -> Result<(), CliError> {
    let shown: Vec<String> = match user {
        Some(user) => book
            .auto_match_card(account, days, &user)?
            .into_iter()
            .map(|(id, [debit, credit])| format!("נרשמה התאמה מספר {id}: {debit} {credit}"))
            .collect(),
        None => book
            .propose_card_matches(account, days)?
            .into_iter()
            .map(|[debit, credit]| format!("הצעה: {debit} {credit}"))
            .collect(),
    };
    if shown.is_empty() {
        println!("לא נמצאו התאמות");
    }
    for line in shown {
        println!("{line}");
    }
    Ok(())
}

/// Runs the rules of a group again on every stored match.
fn check(book: &BookDb) -> Result<(), CliError> {
    let mut failed = 0;
    for account in book.list_accounts()? {
        let groups = book.card_matches(account.code)?;
        if groups.is_empty() {
            continue;
        }
        let lines: BTreeMap<LineId, CardLine> = book
            .card_lines(account.code)?
            .into_iter()
            .map(|line| (line.id, line))
            .collect();
        for group in groups {
            let found: Vec<CardLine> = group
                .lines
                .iter()
                .filter_map(|id| lines.get(id).cloned())
                .collect();
            // A line that left the account would otherwise go unnoticed.
            let result = if found.len() == group.lines.len() {
                check_group(&found, &BTreeSet::new())
            } else {
                Err(CardMatchError::DifferentAccounts)
            };
            if let Err(err) = result {
                println!("התאמה {} בחשבון {}: {err}", group.id, account.code);
                failed += 1;
            }
        }
    }
    if failed > 0 {
        return Err(CliError::CardCheck(failed));
    }
    println!("כל ההתאמות תקינות");
    Ok(())
}
