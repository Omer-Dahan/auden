//! The `auden ai` subcommands.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::Path;

use auden_ai::actions::ACTIONS;
use auden_ai::actions::bank_match::{self, Gathered, Proposal, Scope, Source};
use auden_ai::{AiError, ApiKey, Endpoint, Gate};
use auden_core::bank_match::MAX_SEARCH_DAYS;
use auden_core::business::BusinessNumber;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{
    AiBook, AiSettings, AiSettingsError, Approval, BusinessDb, Channel, KeyStore, StoreError,
};
use clap::{Args, Subcommand, ValueEnum};

use crate::deposit::parse_bank_account;
use crate::doc::user;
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
    /// רשימת הפעולות של העוזר
    #[command(help_template = OPTIONS_TEMPLATE, override_usage = "auden ai actions")]
    Actions,
    /// הרצת פעולה. ההצעות נשמרות רק אחרי אישור
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> ai run bank-match [אפשרויות]"
    )]
    Run(RunArgs),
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

#[derive(Args)]
pub struct RunArgs {
    /// מזהה הפעולה (bank-match)
    #[arg(value_name = "פעולה")]
    action: String,
    /// בנק|סניף|מספר חשבון, חובה כשיש יותר מחשבון אחד
    #[arg(long, value_name = "חשבון בנק")]
    account: Option<String>,
    /// המרחק המרבי בימים בין התאריכים, עד 60
    #[arg(
        long,
        value_name = "ימים",
        default_value_t = 30,
        value_parser = clap::value_parser!(u32).range(0..=i64::from(MAX_SEARCH_DAYS))
    )]
    window: u32,
    /// חשבון העמלות. בלעדיו לא מחפשים הפרש עמלה
    #[arg(long, value_name = "קוד חשבון")]
    fee_account: Option<u32>,
    /// ההפרש הגדול ביותר שנחשב עמלה, בשקלים
    #[arg(long, value_name = "סכום", default_value = "50")]
    max_fee: String,
    /// הצגת מה שהיה יוצא, בלי לשלוח ובלי לשמור
    #[arg(long)]
    dry_run: bool,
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
        AiCommand::Actions => {
            for action in &ACTIONS {
                println!("{} | {}", action.id, action.label);
            }
            Ok(())
        }
        AiCommand::Run(args) => {
            let number = number.ok_or(CliError::AiNeedsBook)?;
            run_action(&db, &number, args)
        }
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

fn run_action(db: &BusinessDb, number: &BusinessNumber, args: RunArgs) -> Result<(), CliError> {
    if !ACTIONS.iter().any(|action| action.id == args.action) {
        return Err(CliError::AiAction(args.action));
    }
    let book = db.open_book_as(number, Channel::Ai)?;
    let account = match &args.account {
        Some(text) => parse_bank_account(text)?,
        None => match book.list_bank_accounts()?.as_slice() {
            [only] => only.account,
            _ => return Err(CliError::AiNeedsAccount),
        },
    };
    let scope = Scope {
        account,
        window: args.window,
        fee_account: args.fee_account,
        max_fee: parse_agorot(&args.max_fee)?,
    };
    if args.dry_run {
        let model = db.ai_settings()?.model;
        match bank_match::preview(db, &book, &scope, &model)? {
            Some(request) => println!("{request:#}"),
            None => println!("אין מה לשלוח: אין שורה שדורשת הכרעה"),
        }
        println!("הרצת ניסיון: דבר לא נשלח ולא נשמר");
        return Ok(());
    }

    let run = bank_match::propose(db, &book, number, &scope, || gate(db, number))?;
    let proposals = &run.checked.proposals;
    for (at, proposal) in proposals.iter().enumerate() {
        print_proposal(at + 1, proposal, &run.gathered);
    }
    for reason in &run.checked.rejected {
        println!("בחירה של הדגם נפסלה: {reason}");
    }
    if run.stopped {
        println!("הדגם לא הגיע לתשובה בתוך מגבלת הסבבים");
    }
    if run.gathered.left_out > 0 {
        println!("{} שורות נוספות לא נשלחו בריצה הזו", run.gathered.left_out);
    }
    let tokens = run.tokens;
    println!(
        "טוקנים בריצה: {} (קלט {}, פלט {}), בקשות: {}{}",
        tokens.total(),
        tokens.input,
        tokens.output,
        tokens.requests,
        if tokens.estimated { ", הערכה" } else { "" },
    );
    if proposals.is_empty() {
        println!("אין הצעות");
        return Ok(());
    }

    let mut failed = None;
    let mut save = |selected: &BTreeSet<usize>| {
        let mut saved = 0;
        for (at, result) in bank_match::apply(&book, &scope, proposals, selected, &user()) {
            match result {
                Ok(()) => saved += 1,
                Err(error) => {
                    println!("הצעה {} לא נשמרה: {error}", at + 1);
                    failed = Some(error);
                }
            }
        }
        println!("נשמרו {saved} התאמות");
    };
    let mut unasked = BTreeSet::new();
    if bank_match::saves_unasked(db, number)? {
        unasked = (0..proposals.len())
            .filter(|&at| proposals[at].may_save_unasked())
            .take(bank_match::MAX_AUTO)
            .collect();
        if !unasked.is_empty() {
            println!("שמירה אוטומטית של ההתאמות החד-משמעיות");
            save(&unasked);
        }
    }
    let waiting: BTreeSet<usize> = (0..proposals.len())
        .filter(|at| !unasked.contains(at))
        .collect();
    if !waiting.is_empty() {
        eprintln!("אילו הצעות לשמור? (מספרים מופרדים בפסיק, all, או שורה ריקה לביטול)");
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        let selected = choose(&line, &waiting)?;
        if selected.is_empty() {
            println!("לא נשמר דבר");
        } else {
            save(&selected);
        }
    }
    failed.map_or(Ok(()), |error| Err(error.into()))
}

/// The proposals named in `line`, as numbered on the screen.
fn choose(line: &str, waiting: &BTreeSet<usize>) -> Result<BTreeSet<usize>, CliError> {
    let line = line.trim();
    if line == "all" {
        return Ok(waiting.clone());
    }
    line.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<usize>()
                .ok()
                .and_then(|number| number.checked_sub(1))
                .filter(|at| waiting.contains(at))
                .ok_or_else(|| CliError::AiChoice(part.to_owned()))
        })
        .collect()
}

fn gate(db: &BusinessDb, number: &BusinessNumber) -> Result<Gate, AiError> {
    let settings = db.ai_settings()?;
    if settings.server.is_empty() || settings.model.is_empty() {
        return Err(AiError::NotConfigured);
    }
    let endpoint = Endpoint::parse(&settings.server)?;
    if !endpoint.is_local() && !db.ai_book(number)?.consent {
        return Err(AiError::NoConsent);
    }
    let key = KeyStore::for_user()?.key_for(&settings.server)?;
    if key.is_none() && !endpoint.is_local() {
        return Err(AiError::NoKey);
    }
    let key = key.map(|key| ApiKey::new(key.reveal()));
    Ok(Gate::new(endpoint, settings.model, key))
}

fn print_proposal(number: usize, proposal: &Proposal, gathered: &Gathered) {
    let source = match proposal.source {
        Source::Code => "חד-משמעי",
        Source::Model => "הצעת הדגם",
    };
    println!("{number}) {source}");
    for row in proposal
        .candidate
        .rows
        .iter()
        .filter_map(|id| gathered.rows.get(id))
    {
        println!(
            "   בנק {} | {} | {} | {}",
            row.id,
            row.date,
            format_agorot(row.amount),
            row.description
        );
    }
    for open in proposal
        .candidate
        .lines
        .iter()
        .filter_map(|id| gathered.lines.get(id))
    {
        println!(
            "   ספרים {} | {} | {} | {}",
            open.line.id,
            open.date,
            format_agorot(open.line.amount),
            open.line.description
        );
    }
    if proposal.candidate.fee != 0 {
        println!("   פקודת עמלה: {}", format_agorot(proposal.candidate.fee));
    }
    if !proposal.why.is_empty() {
        println!("   {}", proposal.why);
    }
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
