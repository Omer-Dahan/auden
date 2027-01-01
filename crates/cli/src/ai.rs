//! The `auden ai` subcommands.

use std::io::BufRead;
use std::path::Path;

use auden_ai::Endpoint;
use auden_core::business::BusinessNumber;
use auden_store::{
    AiBook, AiSettings, AiSettingsError, Approval, BusinessDb, KeyStore, StoreError,
};
use clap::{Args, Subcommand, ValueEnum};

use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const KEY_ENV: &str = "AUDEN_AI_KEY";
/// Clears the list of automatic actions.
const NONE: &str = "none";

#[derive(Subcommand)]
pub enum AiCommand {
    /// הצגה ושינוי של הגדרות העוזר
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden [--book <מספר עסק>] ai settings [אפשרויות]"
    )]
    Settings(SettingsArgs),
    /// שמירת המפתח של הספק, מהקלט או מ-AUDEN_AI_KEY
    #[command(help_template = OPTIONS_TEMPLATE, override_usage = "auden ai key [--delete]")]
    Key {
        /// מחיקת המפתח השמור
        #[arg(long)]
        delete: bool,
    },
    /// יומן השליחה לספק
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden [--book <מספר עסק>] ai log [--show <מספר>]"
    )]
    Log {
        /// הגוף שנשלח בשליחה אחת, אחרי ההסתרה
        #[arg(long, value_name = "מספר")]
        show: Option<i64>,
    },
}

#[derive(Args)]
pub struct SettingsArgs {
    /// כתובת השרת (https, או http לשרת במחשב הזה)
    #[arg(long, value_name = "כתובת")]
    server: Option<String>,
    /// שם הדגם
    #[arg(long, value_name = "דגם")]
    model: Option<String>,
    /// תקרת טוקנים לריצה
    #[arg(long, value_name = "מספר")]
    run_tokens: Option<u32>,
    /// תקרת טוקנים לחודש
    #[arg(long, value_name = "מספר")]
    month_tokens: Option<u32>,
    /// שליחה לענן בעסק: סכומים ותאריכים נשלחים, שמות, טלפונים ומספרי זהות לא
    #[arg(long, value_name = "מצב")]
    cloud: Option<Switch>,
    /// שמירת הצעות בעסק: באישור, או אוטומטית כשההתאמה חד-משמעית
    #[arg(long, value_name = "מצב")]
    approval: Option<ApprovalChoice>,
    /// פעולה אוטומטית בעסק (bank-match), ואפשר לחזור על האפשרות. none מכבה הכול
    #[arg(long, value_name = "פעולה")]
    auto_action: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ApprovalChoice {
    Ask,
    Auto,
}

pub fn run(command: AiCommand, db_path: &Path, book: Option<&str>) -> Result<(), CliError> {
    let db = BusinessDb::open(db_path)?;
    let number: Option<BusinessNumber> = book
        .map(|number| number.parse().map_err(StoreError::from))
        .transpose()?;
    match command {
        AiCommand::Settings(args) => settings(&db, number.as_ref(), args),
        AiCommand::Key { delete } => key(&db, delete),
        AiCommand::Log { show } => log(&db, number.as_ref(), show),
    }
}

fn settings(
    db: &BusinessDb,
    number: Option<&BusinessNumber>,
    args: SettingsArgs,
) -> Result<(), CliError> {
    let per_book = args.cloud.is_some() || args.approval.is_some() || !args.auto_action.is_empty();
    if per_book && number.is_none() {
        return Err(CliError::AiNeedsBook);
    }
    // Everything is checked before anything is saved.
    if let Some(number) = number {
        db.find_business(number)?;
    }
    let auto_actions: Vec<String> = args
        .auto_action
        .iter()
        .filter(|action| *action != NONE)
        .cloned()
        .collect();
    if let Some(unknown) = auto_actions
        .iter()
        .find(|action| !auden_store::AI_ACTIONS.contains(&action.as_str()))
    {
        return Err(StoreError::from(AiSettingsError::UnknownAction(unknown.clone())).into());
    }

    let keys = KeyStore::for_user()?;
    let before = db.ai_settings()?;
    let server = match &args.server {
        Some(address) => Endpoint::parse(address)?.as_str().to_owned(),
        None => before.server.clone(),
    };
    let after = AiSettings {
        server,
        model: args.model.unwrap_or_else(|| before.model.clone()),
        run_tokens: args.run_tokens.unwrap_or(before.run_tokens),
        month_tokens: args.month_tokens.unwrap_or(before.month_tokens),
    };
    if after != before {
        db.set_ai_settings(&after, &keys)?;
        println!("ההגדרות נשמרו");
        if after.server != before.server && !before.server.is_empty() {
            println!("כתובת השרת השתנתה: ההסכמות בוטלו ויש להקליד את המפתח מחדש");
        }
    }
    if let Some(number) = number
        && per_book
    {
        let mut choices = db.ai_book(number)?;
        if let Some(cloud) = args.cloud {
            choices.consent = matches!(cloud, Switch::On);
        }
        if let Some(approval) = args.approval {
            choices.approval = match approval {
                ApprovalChoice::Ask => Approval::Ask,
                ApprovalChoice::Auto => Approval::Auto,
            };
        }
        if !args.auto_action.is_empty() {
            choices.auto_actions = auto_actions;
        }
        db.set_ai_book(number, &choices)?;
        println!("ההגדרות של העסק נשמרו");
    }
    show(db, number, &keys)
}

fn show(db: &BusinessDb, number: Option<&BusinessNumber>, keys: &KeyStore) -> Result<(), CliError> {
    let settings = db.ai_settings()?;
    let or_none = |text: &str| {
        if text.is_empty() {
            "לא הוגדר".to_owned()
        } else {
            text.to_owned()
        }
    };
    println!("כתובת השרת: {}", or_none(&settings.server));
    println!("שם הדגם: {}", or_none(&settings.model));
    println!("תקרת טוקנים לריצה: {}", settings.run_tokens);
    println!("תקרת טוקנים לחודש: {}", settings.month_tokens);
    println!("טוקנים שנוצלו החודש: {}", db.ai_tokens_this_month()?);
    match keys.stored()? {
        None => println!("מפתח: לא נשמר"),
        Some(stored) if stored.server != settings.server => {
            println!("מפתח: נשמר לכתובת אחרת ולא יישלח. יש להקליד אותו מחדש");
        }
        Some(stored) => println!("מפתח: נשמר, מסתיים ב-{}", stored.key.last_four()),
    }
    if let Some(number) = number {
        let AiBook {
            consent,
            approval,
            auto_actions,
        } = db.ai_book(number)?;
        println!("שליחה לענן: {}", if consent { "פעיל" } else { "כבוי" });
        let approval = match approval {
            Approval::Ask => "באישור בלבד",
            Approval::Auto => "אוטומטית כשההתאמה חד-משמעית",
        };
        println!("שמירת הצעות: {approval}");
        let actions = if auto_actions.is_empty() {
            "אין".to_owned()
        } else {
            auto_actions.join(", ")
        };
        println!("פעולות אוטומטיות: {actions}");
    }
    Ok(())
}

/// The key comes from the environment or a line of the input. An argument would stay in the
/// shell history and in the list of processes.
fn key(db: &BusinessDb, delete: bool) -> Result<(), CliError> {
    let keys = KeyStore::for_user()?;
    if delete {
        let removed = keys.delete()?;
        println!(
            "{}",
            if removed {
                "המפתח נמחק"
            } else {
                "לא נשמר מפתח"
            }
        );
        return Ok(());
    }
    let server = db.ai_settings()?.server;
    if server.is_empty() {
        return Err(StoreError::from(AiSettingsError::NoServer).into());
    }
    let typed = match std::env::var(KEY_ENV) {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            eprintln!("מפתח:");
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            line
        }
    };
    if typed.trim().is_empty() {
        return Err(CliError::NoKey);
    }
    keys.save(&server, &typed)?;
    if let Some(saved) = keys.key_for(&server)? {
        println!("המפתח נשמר, מסתיים ב-{}", saved.last_four());
    }
    if cfg!(not(windows)) {
        println!("הקובץ אינו מוצפן ורק המשתמש שלך יכול לקרוא אותו");
    }
    Ok(())
}

fn log(
    db: &BusinessDb,
    number: Option<&BusinessNumber>,
    show: Option<i64>,
) -> Result<(), CliError> {
    let rows = db.ai_log(number)?;
    if let Some(wanted) = show {
        let row = rows
            .iter()
            .find(|row| row.id == wanted)
            .ok_or_else(|| StoreError::from(AiSettingsError::NoSuchSend(wanted)))?;
        match &row.body {
            Some(body) => println!("{body}"),
            None => println!("הגוף נמחק אחרי 30 יום"),
        }
        return Ok(());
    }
    if rows.is_empty() {
        println!("אין שליחות ביומן");
    }
    for row in rows {
        println!(
            "{} | {} | {} | {} | {} | {} | {} | {} בתים | {} טוקנים | {}",
            row.id,
            row.at,
            row.number.as_deref().unwrap_or("-"),
            row.os_user,
            row.action,
            row.server,
            row.model,
            row.bytes,
            row.tokens,
            row.outcome,
        );
    }
    Ok(())
}
