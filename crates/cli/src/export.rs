//! The `auden export` subcommands. They work on the book selected with `--book`.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use auden_core::journal::parse_date;
use auden_core::vat::vat_period;
use auden_store::{BusinessDb, StoreError};
use clap::{Args, Subcommand};
use tempfile::NamedTempFile;

use crate::journal::CliError;
use crate::report::PeriodArgs;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ExportCommand {
    /// כרטסת חשבון לתקופה
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}",
        override_usage = "auden --book <מספר עסק> export ledger <קוד חשבון> --from <תאריך> --to <תאריך> --csv <קובץ>"
    )]
    Ledger {
        /// קוד החשבון
        #[arg(value_name = "קוד")]
        account_code: u32,
        #[command(flatten)]
        period: PeriodArgs,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// התאמת כרטסת לתאריך
    #[command(
        help_template = "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}",
        override_usage = "auden --book <מספר עסק> export card-match <קוד חשבון> --to <תאריך> --csv <קובץ>"
    )]
    CardMatch {
        /// קוד החשבון
        #[arg(value_name = "קוד")]
        account_code: u32,
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// מאזן בוחן לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export trial-balance --from <תאריך> --to <תאריך> --csv <קובץ>"
    )]
    TrialBalance {
        #[command(flatten)]
        period: PeriodArgs,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// רשימת הלקוחות והספקים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export customers --csv <קובץ>"
    )]
    Customers(CsvArgs),
    /// דוח רווח והפסד לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export pnl --from <תאריך> --to <תאריך> --csv <קובץ>"
    )]
    Pnl {
        #[command(flatten)]
        period: PeriodArgs,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// דוח מע"מ לחודש או לשנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export vat --year <שנה> [--month <1-12>] --csv <קובץ>"
    )]
    Vat {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חודש 1-12 (ללא חודש: כל השנה)
        #[arg(long, value_name = "חודש")]
        month: Option<u32>,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// ריכוז תרומות שנתי לפי תורם
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export donations --year <שנה> \
                          [--customer <מספר כרטיס>] --csv <קובץ>"
    )]
    Donations {
        /// שנת המס
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// תורם אחד בלבד
        #[arg(long, value_name = "מספר כרטיס")]
        customer: Option<i64>,
        #[command(flatten)]
        output: CsvArgs,
    },
    /// דוח גיול יתרות לתאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> export aging --to <תאריך> --csv <קובץ>"
    )]
    Aging {
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
        #[command(flatten)]
        output: CsvArgs,
    },
}

#[derive(Args)]
pub struct CsvArgs {
    /// קובץ ה-CSV לכתיבה
    #[arg(long, value_name = "קובץ")]
    csv: PathBuf,
    /// החלפת קובץ CSV קיים
    #[arg(long)]
    force: bool,
}

pub fn run(command: ExportCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    let (content, output) = match command {
        ExportCommand::Ledger {
            account_code,
            period,
            output,
        } => (book.ledger_csv(account_code, period.period()?)?, output),
        ExportCommand::CardMatch {
            account_code,
            to,
            output,
        } => {
            let table = book.card_match_table(account_code, parse_date(&to)?)?;
            (table.csv(), output)
        }
        ExportCommand::TrialBalance { period, output } => {
            (book.trial_balance_csv(period.period()?)?, output)
        }
        ExportCommand::Customers(output) => (book.customers_csv()?, output),
        ExportCommand::Pnl { period, output } => {
            (book.profit_and_loss_csv(period.period()?)?, output)
        }
        ExportCommand::Vat {
            year,
            month,
            output,
        } => {
            let period = vat_period(year, month).map_err(StoreError::from)?;
            (book.vat_csv(period)?, output)
        }
        ExportCommand::Donations {
            year,
            customer,
            output,
        } => (book.donor_table(year, customer)?.csv(), output),
        ExportCommand::Aging { to, output } => (book.aging_csv(parse_date(&to)?)?, output),
    };
    write_csv(&output, content.as_bytes())?;
    println!("הדוח נכתב אל {}", output.csv.display());
    Ok(())
}

/// Writes through a temp file beside the target, which is created with mode 0600 and then moved
/// into place, so a reader never sees half a report and a symlink is replaced, not followed.
fn write_csv(output: &CsvArgs, content: &[u8]) -> Result<(), CliError> {
    let path = &output.csv;
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
    {
        return Err(CliError::NotCsv(path.clone()));
    }
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(content)?;
    let written = if output.force {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    };
    written.map_err(|failed| match failed.error.kind() {
        ErrorKind::AlreadyExists => CliError::CsvExists(path.clone()),
        _ => CliError::Io(failed.error),
    })?;
    Ok(())
}
