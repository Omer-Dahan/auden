//! The `auden report` subcommands. They work on the book selected with `--book`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use auden_core::account::{AccountType, Side};
use auden_core::aging::{
    AgedAmounts, Bucket, OpenEntry, aging, balance, due_documents, monthly_aging,
};
use auden_core::budget::{
    BudgetPeriod, Figures, budget_report, comparative_budget, monthly_budget, totals_by_type,
};
use auden_core::customer::{CardKind, CustomerError, WithholdingRate};
use auden_core::deposit::DepositError;
use auden_core::document::format_quantity;
use auden_core::journal::{EntryStatus, JournalEntry, parse_date};
use auden_core::management::{advance, interest, missing_numbers, parse_tax_response};
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::profit::{self, Profit, ProfitReport};
use auden_core::report::{Period, balance_side, trial_balance};
use auden_core::sales::{Sale, by_customer, by_item, by_month, totals};
use auden_core::search::TextFilter;
use auden_core::statements::{Section, balance_sheet, profit_and_loss};
use auden_core::vat::{Against, VatReport, compare_vat, vat_period, vat_report, vat_summary};
use auden_store::{BookDb, BusinessDb, Cell, ImportedEntry, StoreError, WithholdingSide};
use chrono::{Datelike, NaiveDate};
use clap::{Args, Subcommand, ValueEnum};

use crate::deposit::parse_bank_account;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";
const LEDGER_TEMPLATE: &str =
    "{about}\n\nשימוש: {usage}\n\nארגומנטים:\n{positionals}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum ReportCommand {
    /// כרטסת חשבון לתקופה
    #[command(
        help_template = LEDGER_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report ledger <קוד חשבון> --from <תאריך> --to <תאריך>"
    )]
    Ledger {
        /// קוד החשבון
        #[arg(value_name = "קוד")]
        account_code: u32,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// מאזן בוחן לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report trial-balance --from <תאריך> --to <תאריך> [--opening]"
    )]
    TrialBalance {
        #[command(flatten)]
        period: PeriodArgs,
        /// כולל יתרות פתיחה, ולא רק תנועות התקופה
        #[arg(long)]
        opening: bool,
    },
    /// דוח רווח והפסד לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report pnl --from <תאריך> --to <תאריך>"
    )]
    Pnl(PeriodArgs),
    /// דוח תקציב: תקציב מול ביצוע לחשבון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report budget --year <שנה> [--from-month <חודש>] [--to-month <חודש>]"
    )]
    Budget(BudgetArgs),
    /// דוח תקציב השוואתי: מול אותם חודשים בשנה הקודמת
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report budget-comparative --year <שנה> [--from-month <חודש>] [--to-month <חודש>]"
    )]
    BudgetComparative(BudgetArgs),
    /// דוח תקציב לפי חודשים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report budget-monthly --year <שנה> [--from-month <חודש>] [--to-month <חודש>]"
    )]
    BudgetMonthly(BudgetArgs),
    /// מאזן לתאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report balance-sheet --to <תאריך>"
    )]
    BalanceSheet {
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// התאמת בנק: יתרות, הפרש ותנועות לא מותאמות לתאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report bank-recon --account <בנק|סניף|מספר> --to <תאריך>"
    )]
    BankRecon {
        /// בנק|סניף|מספר חשבון
        #[arg(long, value_name = "חשבון בנק")]
        account: String,
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// התאמת כרטסת: התאמות ושורות פתוחות לתאריך
    #[command(
        help_template = LEDGER_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report card-match <קוד חשבון> --to <תאריך>"
    )]
    CardMatch {
        /// קוד החשבון
        #[arg(value_name = "קוד")]
        account_code: u32,
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// יתרת לקוח
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report customer-balance --customer <מספר כרטיס>"
    )]
    CustomerBalance {
        /// מספר כרטיס הלקוח
        #[arg(long, value_name = "מספר כרטיס")]
        customer: i64,
    },
    /// יתרות ספקים: חשבוניות הוצאה פתוחות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report supplier-balance [--to <תאריך>]"
    )]
    SupplierBalance {
        /// נכון לתאריך (YYYY-MM-DD, ברירת מחדל: היום)
        #[arg(long, value_name = "תאריך")]
        to: Option<String>,
    },
    /// דוח גיול יתרות לתאריך
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report aging --to <תאריך>"
    )]
    Aging {
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// מסמכים פתוחים של לקוח או של כל הלקוחות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report open-docs [--customer <מספר כרטיס>]"
    )]
    OpenDocs {
        /// מספר כרטיס הלקוח (ללא לקוח: כל הלקוחות)
        #[arg(long, value_name = "מספר כרטיס")]
        customer: Option<i64>,
    },
    /// מסמכים לתשלום לפי מועד פירעון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report due-docs --to <תאריך>"
    )]
    DueDocs {
        /// מועד פירעון עד תאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// גיול חובות לפי חודשים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report debt-aging --to <תאריך>"
    )]
    DebtAging {
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// דוח מע"מ לחודש או לשנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report vat --year <שנה> [--month <1-12>]"
    )]
    Vat {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חודש 1-12 (ללא חודש: כל השנה)
        #[arg(long, value_name = "חודש")]
        month: Option<u32>,
    },
    /// דוח מע"מ השוואתי: חודש מול החודש הקודם או אשתקד
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report vat-comparative --year <שנה> --month <1-12> --against prev|last-year"
    )]
    VatComparative {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// חודש 1-12
        #[arg(long, value_name = "חודש")]
        month: u32,
        /// השוואה מול: prev (החודש הקודם), last-year (אותו חודש אשתקד)
        #[arg(long, value_name = "תקופה", hide_possible_values = true)]
        against: VatAgainst,
    },
    /// דוח יתרות מע"מ מצטבר מתחילת השנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report vat-summary --year <שנה> --month <1-12>"
    )]
    VatSummary {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// עד חודש 1-12, כולל
        #[arg(long, value_name = "חודש")]
        month: u32,
    },
    /// דוח ניכוי מס במקור מלקוחות או מספקים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report withholding --side customers|suppliers --from <תאריך> --to <תאריך>"
    )]
    Withholding {
        /// צד: customers (לקוחות), suppliers (ספקים)
        #[arg(long, value_name = "צד", value_parser = ["customers", "suppliers"], hide_possible_values = true)]
        side: String,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// דוח מכירות לפי חודש, לקוח או פריט
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report sales --by month|customer|item --from <תאריך> --to <תאריך>"
    )]
    Sales {
        /// חלוקה: month (חודש), customer (לקוח), item (פריט)
        #[arg(long, value_name = "חלוקה", hide_possible_values = true)]
        by: SalesBy,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// דוח רווח למסמכים, לפי פריטים או לפי לקוחות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report profit --by doc|item|customer --from <תאריך> --to <תאריך>"
    )]
    Profit {
        /// חלוקה: doc (מסמך), item (פריט), customer (לקוח)
        #[arg(long, value_name = "חלוקה", hide_possible_values = true)]
        by: ProfitBy,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// הכנסות והוצאות של פרויקט בתקופה, ותנועות שלא שויכו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report project --code <קוד> --from <תאריך> --to <תאריך>"
    )]
    Project {
        /// קוד הפרויקט
        #[arg(long, value_name = "קוד")]
        code: u32,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// צ'קים לפי תאריך פרעון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report checks --from <תאריך> --to <תאריך>"
    )]
    Checks(PeriodArgs),
    /// איתור תנועות בהנהלת החשבונות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report find-entries --from <תאריך> --to <תאריך> [--account <קוד חשבון>] [--sort-code <קוד>] [--ref <אסמכתא>] [--description <תיאור>] [--amount <סכום>]"
    )]
    FindEntries {
        /// קוד החשבון
        #[arg(long, value_name = "קוד חשבון")]
        account: Option<u32>,
        #[command(flatten)]
        search: SearchArgs,
    },
    /// איתור תנועות בדפי הבנק לצורך התאמה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report find-bank --from <תאריך> --to <תאריך> [--account <בנק|סניף|מספר>] [--sort-code <קוד>] [--ref <אסמכתא>] [--description <תיאור>] [--amount <סכום>]"
    )]
    FindBank {
        /// בנק|סניף|מספר חשבון
        #[arg(long, value_name = "חשבון בנק")]
        account: Option<String>,
        #[command(flatten)]
        search: SearchArgs,
    },
    /// דוח מקדמות למס הכנסה לפי מחזור
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report advances --year <שנה> --month <1-12> --rate <אחוז>"
    )]
    Advances {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
        /// עד חודש 1-12, כולל
        #[arg(long, value_name = "חודש")]
        month: u32,
        /// אחוז המקדמות מהמחזור
        #[arg(long, value_name = "אחוז")]
        rate: String,
    },
    /// דוח קניות לתקופה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report purchases --from <תאריך> --to <תאריך>"
    )]
    Purchases(PeriodArgs),
    /// דוח סכומים לגביה לפי לקוחות
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report collections --to <תאריך>"
    )]
    Collections {
        /// נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// מערכת 1000: סיכום קליטת קובץ התשובה, ללא עדכון הכרטיסים
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report system-1000 --file <קובץ> --as-of <תאריך>"
    )]
    #[command(name = "system-1000")]
    System1000 {
        /// קובץ תשובה: שורות של מספר זהות,אחוז ניכוי,בתוקף עד
        #[arg(long, value_name = "קובץ")]
        file: PathBuf,
        /// תאריך בדיקת התוקף (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        as_of: String,
    },
    /// דוח אינדקס קודי מיון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report sort-code-index"
    )]
    SortCodeIndex,
    /// דוח אינדקס כרטיסי חשבון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report account-index --to <תאריך>"
    )]
    AccountIndex {
        /// יתרות נכון לתאריך (YYYY-MM-DD)
        #[arg(long, value_name = "תאריך")]
        to: String,
    },
    /// דוח רציפות אסמכתאות לשנה
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report continuity --year <שנה>"
    )]
    Continuity {
        /// שנה
        #[arg(long, value_name = "שנה")]
        year: i32,
    },
    /// דוח חישוב ריבית לחשבון
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report interest --account <קוד> --from <תאריך> --to <תאריך> --rate <אחוז> [--credit-rate <אחוז>]"
    )]
    Interest {
        /// קוד החשבון
        #[arg(long, value_name = "קוד")]
        account: u32,
        /// ריבית שנתית על יתרת חובה, באחוזים
        #[arg(long, value_name = "אחוז")]
        rate: String,
        /// ריבית שנתית על יתרת זכות, באחוזים (ברירת מחדל: 0)
        #[arg(long, value_name = "אחוז")]
        credit_rate: Option<String>,
        #[command(flatten)]
        period: PeriodArgs,
    },
    /// דוח פקודות יומן בטיוטא
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report drafts --from <תאריך> --to <תאריך>"
    )]
    Drafts(PeriodArgs),
    /// דוח מסמכים שנקלטו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report imported-docs [--from <תאריך>] [--to <תאריך>]"
    )]
    ImportedDocs(OpenPeriodArgs),
    /// דוח פקודות יומן של מסמכים שנקלטו
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> report imported-journal [--from <תאריך>] [--to <תאריך>]"
    )]
    ImportedJournal(OpenPeriodArgs),
}

/// A period whose ends may be left open.
#[derive(Args)]
pub struct OpenPeriodArgs {
    /// מתאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    from: Option<String>,
    /// עד תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    to: Option<String>,
}

impl OpenPeriodArgs {
    fn bounds(&self) -> Result<(NaiveDate, NaiveDate), CliError> {
        Ok((
            parse_date(self.from.as_deref().unwrap_or("0001-01-01"))?,
            parse_date(self.to.as_deref().unwrap_or("9999-12-31"))?,
        ))
    }
}

#[derive(Args)]
pub struct SearchArgs {
    #[command(flatten)]
    period: PeriodArgs,
    /// קוד מיון של החשבון
    #[arg(long, value_name = "קוד")]
    sort_code: Option<u32>,
    /// חלק מהאסמכתא
    #[arg(long = "ref", value_name = "אסמכתא")]
    reference: Option<String>,
    /// חלק מהתיאור
    #[arg(long, value_name = "תיאור")]
    description: Option<String>,
    /// סכום מדויק בשקלים, ללא סימן
    #[arg(long, value_name = "סכום")]
    amount: Option<String>,
}

impl SearchArgs {
    fn filter(&self) -> Result<TextFilter, CliError> {
        Ok(TextFilter {
            reference: self.reference.clone(),
            description: self.description.clone(),
            amount: self.amount.as_deref().map(parse_agorot).transpose()?,
        })
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum VatAgainst {
    Prev,
    LastYear,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SalesBy {
    Month,
    Customer,
    Item,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ProfitBy {
    Doc,
    Item,
    Customer,
}

#[derive(Args)]
pub struct BudgetArgs {
    /// שנה
    #[arg(long, value_name = "שנה")]
    year: i32,
    /// מחודש
    #[arg(
        long,
        value_name = "חודש",
        default_value_t = 1,
        hide_default_value = true
    )]
    from_month: u32,
    /// עד חודש
    #[arg(
        long,
        value_name = "חודש",
        default_value_t = 12,
        hide_default_value = true
    )]
    to_month: u32,
}

impl BudgetArgs {
    fn period(&self) -> Result<BudgetPeriod, StoreError> {
        Ok(BudgetPeriod::new(
            self.year,
            self.from_month,
            self.to_month,
        )?)
    }
}

#[derive(Args)]
pub struct PeriodArgs {
    /// מתאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    from: String,
    /// עד תאריך (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    to: String,
}

impl PeriodArgs {
    pub(crate) fn period(&self) -> Result<Period, CliError> {
        Ok(Period::new(parse_date(&self.from)?, parse_date(&self.to)?)?)
    }
}

pub fn run(command: ReportCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        ReportCommand::Ledger {
            account_code,
            period,
        } => print_ledger(&book, account_code, period.period()?),
        ReportCommand::TrialBalance { period, opening } => {
            if opening {
                print_opened_trial_balance(&book, period.period()?)
            } else {
                print_trial_balance(&book, period.period()?)
            }
        }
        ReportCommand::Withholding { side, period } => {
            let side = match side.as_str() {
                "suppliers" => WithholdingSide::Suppliers,
                // The parser allows only one other value.
                _ => WithholdingSide::Customers,
            };
            print_withholding(&book, side, period.period()?)?;
            Ok(())
        }
        ReportCommand::Pnl(period) => print_profit_and_loss(&book, period.period()?),
        ReportCommand::Budget(args) => print_budget(&book, args.period()?),
        ReportCommand::BudgetComparative(args) => print_comparative_budget(&book, args.period()?),
        ReportCommand::BudgetMonthly(args) => print_monthly_budget(&book, args.period()?),
        ReportCommand::BalanceSheet { to } => print_balance_sheet(&book, parse_date(&to)?),
        ReportCommand::BankRecon { account, to } => {
            print_bank_recon(&book, &account, parse_date(&to)?)
        }
        ReportCommand::CardMatch { account_code, to } => {
            print_card_match(&book, account_code, parse_date(&to)?)
        }
        ReportCommand::CustomerBalance { customer } => print_customer_balance(&book, customer),
        ReportCommand::SupplierBalance { to } => {
            let as_of = match to {
                Some(text) => parse_date(&text)?,
                None => chrono::Local::now().date_naive(),
            };
            print_supplier_balance(&book, as_of)
        }
        ReportCommand::Aging { to } => print_aging(&book, parse_date(&to)?),
        ReportCommand::OpenDocs { customer } => print_open_docs(&book, customer),
        ReportCommand::DueDocs { to } => print_due_docs(&book, parse_date(&to)?),
        ReportCommand::DebtAging { to } => print_debt_aging(&book, parse_date(&to)?),
        ReportCommand::Vat { year, month } => {
            let period = vat_period(year, month).map_err(StoreError::from)?;
            print_vat(&book, period)
        }
        ReportCommand::VatComparative {
            year,
            month,
            against,
        } => {
            let against = match against {
                VatAgainst::Prev => Against::PreviousMonth,
                VatAgainst::LastYear => Against::SameMonthLastYear,
            };
            print_vat_comparative(&book, year, month, against)
        }
        ReportCommand::VatSummary { year, month } => print_vat_summary(&book, year, month),
        ReportCommand::Sales { by, period } => print_sales(&book, by, period.period()?),
        ReportCommand::Profit { by, period } => print_profit(&book, by, period.period()?),
        ReportCommand::Project { code, period } => print_project(&book, code, period.period()?),
        ReportCommand::Checks(period) => print_checks(&book, period.period()?),
        ReportCommand::FindEntries { account, search } => {
            print_found_entries(&book, account, &search)
        }
        ReportCommand::FindBank { account, search } => {
            print_found_bank_rows(&book, account.as_deref(), &search)
        }
        ReportCommand::Advances { year, month, rate } => {
            print_advances(&book, year, month, parse_percent(&rate)?)
        }
        ReportCommand::Purchases(period) => print_purchases(&book, period.period()?),
        ReportCommand::Collections { to } => print_collections(&book, parse_date(&to)?),
        ReportCommand::System1000 { file, as_of } => {
            print_system_1000(&book, &file, parse_date(&as_of)?)
        }
        ReportCommand::SortCodeIndex => print_sort_code_index(&book),
        ReportCommand::AccountIndex { to } => print_account_index(&book, parse_date(&to)?),
        ReportCommand::Continuity { year } => print_continuity(&book, year),
        ReportCommand::Interest {
            account,
            rate,
            credit_rate,
            period,
        } => {
            let credit = credit_rate.as_deref().map(parse_percent).transpose()?;
            print_interest(
                &book,
                account,
                period.period()?,
                parse_percent(&rate)?,
                credit.unwrap_or(0),
            )
        }
        ReportCommand::Drafts(period) => print_drafts(&book, period.period()?),
        ReportCommand::ImportedDocs(period) => {
            let (from, to) = period.bounds()?;
            print_imported_documents(&book, from, to)
        }
        ReportCommand::ImportedJournal(period) => {
            let (from, to) = period.bounds()?;
            print_imported_journal(&book, from, to)
        }
    }
}

fn account_names(book: &BookDb) -> Result<BTreeMap<u32, String>, StoreError> {
    let accounts = book.list_accounts()?;
    Ok(accounts.into_iter().map(|a| (a.code, a.name)).collect())
}

/// Every line of an entry refers to an existing account, so the fallback is never printed.
fn account_name(names: &BTreeMap<u32, String>, code: u32) -> &str {
    names.get(&code).map_or("", String::as_str)
}

fn print_imported_documents(book: &BookDb, from: NaiveDate, to: NaiveDate) -> Result<(), CliError> {
    let rows = book.imported_documents(from, to, 0..=u32::MAX)?;
    let names = account_names(book)?;
    println!("דוח מסמכים שנקלטו");
    println!("תאריך | סוג | מספר | ספק | סכום | קובץ תמונה");
    for row in &rows {
        println!(
            "{} | {} | {} | {} {} | {} | {}",
            row.date,
            row.reference,
            row.number,
            row.account,
            account_name(&names, row.account),
            format_agorot(row.amount),
            row.image
        );
    }
    println!("מספר מסמכים: {}", rows.len());
    Ok(())
}

fn print_imported_journal(book: &BookDb, from: NaiveDate, to: NaiveDate) -> Result<(), CliError> {
    let rows = book.imported_entries_between(from, to)?;
    let names = account_names(book)?;
    println!("דוח פקודות יומן של מסמכים שנקלטו");
    println!("תאריך | חשבון | אסמכתא | תיאור | סוג | סכום");
    let mut count = 0;
    for ImportedEntry { entry, .. } in &rows {
        for line in &entry.lines {
            println!(
                "{} | {} {} | {} {} | {} | {} | {}",
                entry.date,
                line.account,
                account_name(&names, line.account),
                entry.reference,
                entry.number,
                entry.description,
                match line.side {
                    Side::Debit => "חובה",
                    Side::Credit => "זכות",
                },
                format_agorot(line.amount)
            );
            count += 1;
        }
    }
    println!("מספר שורות: {count}");
    Ok(())
}

fn print_project(book: &BookDb, code: u32, period: Period) -> Result<(), CliError> {
    let project = book.find_project(code)?;
    let report = book.project_report(code, period)?;

    println!(
        "דוח פרויקט {code} {} לתקופה {} עד {}",
        project.name,
        period.from(),
        period.to()
    );
    println!("סה\"כ הכנסות: {}", ils(report.income));
    println!("סה\"כ הוצאות: {}", ils(report.expense));
    println!("נטו: {}", ils(report.net()));
    if report.unassigned.is_empty() {
        return Ok(());
    }
    println!("תנועות ללא פרויקט:");
    println!("תאריך | אסמכתא | מספר | חשבון | סוג | סכום");
    for line in report.unassigned {
        println!(
            "{} | {} | {} | {} | {} | {}",
            line.date,
            line.reference,
            line.number,
            line.account,
            if line.income {
                "הכנסה"
            } else {
                "הוצאה"
            },
            ils(line.amount),
        );
    }
    Ok(())
}

/// The whole history up to the end of the period, needed for opening balances.
fn entries_until(book: &BookDb, period: Period) -> Result<Vec<JournalEntry>, StoreError> {
    book.list_entries(NaiveDate::MIN, period.to())
}

fn print_ledger(book: &BookDb, code: u32, period: Period) -> Result<(), CliError> {
    let account = book
        .list_accounts()?
        .into_iter()
        .find(|account| account.code == code)
        .ok_or(StoreError::AccountNotFound(code))?;
    let report = book.ledger(code, period)?;

    println!(
        "כרטסת חשבון {code} {} לתקופה {} עד {}",
        account.name,
        period.from(),
        period.to()
    );
    println!("יתרת פתיחה: {}", balance_text(report.opening));
    println!("תאריך | אסמכתא | מספר | תיאור | חובה | זכות | יתרה");
    for line in report.lines {
        let (debit, credit) = match line.side {
            Side::Debit => (ils(line.amount), String::new()),
            Side::Credit => (String::new(), ils(line.amount)),
        };
        println!(
            "{} | {} | {} | {} | {debit} | {credit} | {}",
            line.date,
            line.reference,
            line.number,
            line.description,
            balance_text(line.balance),
        );
    }
    println!("יתרת סגירה: {}", balance_text(report.closing));
    Ok(())
}

fn print_trial_balance(book: &BookDb, period: Period) -> Result<(), CliError> {
    let accounts = book.list_accounts()?;
    let report = trial_balance(&accounts, &entries_until(book, period)?, period)?;

    println!("מאזן בוחן לתקופה {} עד {}", period.from(), period.to());
    println!("חשבון | שם החשבון | חובה | זכות | יתרה");
    for row in report.rows {
        println!(
            "{} | {} | {} | {} | {}",
            row.code,
            row.name,
            ils(row.totals.debit),
            ils(row.totals.credit),
            balance_text(row.balance),
        );
    }
    println!(
        "סה\"כ | | {} | {} |",
        ils(report.totals.debit),
        ils(report.totals.credit)
    );
    Ok(())
}

fn print_opened_trial_balance(book: &BookDb, period: Period) -> Result<(), CliError> {
    let report = book.opened_trial_balance(period)?;

    println!(
        "מאזן בוחן כולל יתרות פתיחה לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    println!("חשבון | שם החשבון | פתיחה | חובה | זכות | יתרה");
    for (brought, row) in report.rows {
        println!(
            "{} | {} | {} | {} | {} | {}",
            row.code,
            row.name,
            balance_text(brought),
            ils(row.totals.debit),
            ils(row.totals.credit),
            balance_text(row.balance),
        );
    }
    println!(
        "סה\"כ יתרות פתיחה: חובה {}, זכות {}",
        ils(report.opening.debit),
        ils(report.opening.credit)
    );
    println!(
        "סה\"כ תנועות: חובה {}, זכות {}",
        ils(report.totals.debit),
        ils(report.totals.credit)
    );
    Ok(())
}

fn print_withholding(book: &BookDb, side: WithholdingSide, period: Period) -> Result<(), CliError> {
    let lines = book.withholding_report(side, period.from(), period.to())?;
    let (title, party) = match side {
        WithholdingSide::Customers => ("ניכוי מס במקור מלקוחות", "לקוח"),
        WithholdingSide::Suppliers => ("ניכוי מס במקור מספקים", "ספק"),
    };
    println!("{title} לתקופה {} עד {}", period.from(), period.to());
    println!("{party} | ת\"ז/ח.פ | תשלומים | סכום לפני ניכוי | נוכה | שולם");
    let (mut gross, mut withheld) = (0, 0);
    for line in &lines {
        println!(
            "{} | {} | {} | {} | {} | {}",
            line.name,
            line.tax_id.as_deref().unwrap_or("-"),
            line.payments,
            format_agorot(line.gross),
            format_agorot(line.withheld),
            format_agorot(line.gross - line.withheld),
        );
        gross += line.gross;
        withheld += line.withheld;
    }
    println!(
        "סה\"כ לפני ניכוי {}, נוכה {}, שולם {}",
        format_agorot(gross),
        format_agorot(withheld),
        format_agorot(gross - withheld),
    );
    Ok(())
}

fn print_profit_and_loss(book: &BookDb, period: Period) -> Result<(), CliError> {
    let entries = book.list_entries(period.from(), period.to())?;
    let report = profit_and_loss(&book.list_accounts()?, &entries, period)?;

    println!("דוח רווח והפסד לתקופה {} עד {}", period.from(), period.to());
    println!("חשבון | שם החשבון | סכום");
    for (number, section) in &report.sections {
        print_section(&format!("סעיף {number}"), section);
    }
    println!("רווח (הפסד) נקי: {}", ils(report.net));
    print_unclassified(&report.unclassified);
    Ok(())
}

/// All journal entries of the years, both included.
fn year_entries(book: &BookDb, from: i32, to: i32) -> Result<Vec<JournalEntry>, StoreError> {
    let first = NaiveDate::from_ymd_opt(from, 1, 1).unwrap_or(NaiveDate::MIN);
    let last = NaiveDate::from_ymd_opt(to, 12, 31).unwrap_or(NaiveDate::MAX);
    book.list_entries(first, last)
}

fn budget_title(title: &str, period: BudgetPeriod) -> String {
    format!(
        "{title} לשנת {}, חודשים {} עד {}",
        period.year(),
        period.from(),
        period.to()
    )
}

fn budget_columns(figures: Figures) -> Result<String, StoreError> {
    let used = figures.used().map_or_else(|| "-".to_owned(), percent);
    Ok(format!(
        "{} | {} | {} | {used}",
        ils(figures.budget),
        ils(figures.actual),
        ils(figures.remaining()?),
    ))
}

fn print_budget(book: &BookDb, period: BudgetPeriod) -> Result<(), CliError> {
    let year = period.year();
    let rows = budget_report(
        &book.list_accounts()?,
        &book.list_budgets(year, year)?,
        &year_entries(book, year, year)?,
        period,
    )
    .map_err(StoreError::from)?;

    println!("{}", budget_title("דוח תקציב", period));
    println!("חשבון | שם החשבון | תקציב | ביצוע | יתרה | ניצול");
    for row in &rows {
        println!(
            "{} | {} | {}",
            row.code,
            row.name,
            budget_columns(row.figures)?
        );
    }
    let totals =
        totals_by_type(rows.iter().map(|row| (row.kind, row.figures))).map_err(StoreError::from)?;
    for (kind, figures) in totals {
        println!("סה\"כ {} | {}", kind.label(), budget_columns(figures)?);
    }
    Ok(())
}

fn print_comparative_budget(book: &BookDb, period: BudgetPeriod) -> Result<(), CliError> {
    let previous = period.previous_year().year();
    let rows = comparative_budget(
        &book.list_accounts()?,
        &book.list_budgets(previous, period.year())?,
        &year_entries(book, previous, period.year())?,
        period,
    )
    .map_err(StoreError::from)?;

    println!("{}", budget_title("דוח תקציב השוואתי", period));
    println!(
        "חשבון | שם החשבון | תקציב {0} | ביצוע {0} | תקציב {previous} | ביצוע {previous}",
        period.year()
    );
    let columns = |current: Figures, earlier: Figures| {
        [
            current.budget,
            current.actual,
            earlier.budget,
            earlier.actual,
        ]
        .map(ils)
        .join(" | ")
    };
    for row in &rows {
        let figures = row.figures;
        println!(
            "{} | {} | {}",
            row.code,
            row.name,
            columns(figures.current, figures.previous)
        );
    }
    let current = totals_by_type(rows.iter().map(|row| (row.kind, row.figures.current)))
        .map_err(StoreError::from)?;
    let earlier = totals_by_type(rows.iter().map(|row| (row.kind, row.figures.previous)))
        .map_err(StoreError::from)?;
    // Both come from the same rows, so the types are in the same order.
    for ((kind, current), (_, earlier)) in current.into_iter().zip(earlier) {
        println!("סה\"כ {} | {}", kind.label(), columns(current, earlier));
    }
    Ok(())
}

fn print_monthly_budget(book: &BookDb, period: BudgetPeriod) -> Result<(), CliError> {
    let year = period.year();
    let rows = monthly_budget(
        &book.list_accounts()?,
        &book.list_budgets(year, year)?,
        &year_entries(book, year, year)?,
        period,
    )
    .map_err(StoreError::from)?;

    println!("{}", budget_title("דוח תקציב לפי חודשים", period));
    println!("חשבון | שם החשבון | חודש | תקציב | ביצוע | יתרה | ניצול");
    for row in &rows {
        for &(month, figures) in &row.figures.months {
            println!(
                "{} | {} | {month} | {}",
                row.code,
                row.name,
                budget_columns(figures)?
            );
        }
        println!(
            "{} | {} | סה\"כ | {}",
            row.code,
            row.name,
            budget_columns(row.figures.total)?
        );
    }
    Ok(())
}

fn print_balance_sheet(book: &BookDb, to: NaiveDate) -> Result<(), CliError> {
    let entries = book.list_entries(NaiveDate::MIN, to)?;
    let report = balance_sheet(&book.list_accounts()?, &entries, to)?;

    println!("מאזן נכון לתאריך {to}");
    println!("חשבון | שם החשבון | סכום");
    print_section("נכסים", &report.assets);
    print_section("התחייבויות", &report.liabilities);
    print_section("הון", &report.equity);
    println!("רווח (הפסד) שטרם נסגר להון: {}", ils(report.profit));
    print_unclassified(&report.unclassified);
    println!("סה\"כ נכסים: {}", ils(report.assets.total));
    println!(
        "סה\"כ התחייבויות והון: {}",
        ils(report.liabilities_and_equity)
    );
    if report.gap == 0 {
        println!("המאזן מאוזן");
    } else {
        println!(
            "המאזן אינו מאוזן, הפרש (נכסים פחות התחייבויות והון): {}",
            ils(report.gap)
        );
    }
    Ok(())
}

fn print_section(title: &str, section: &Section) {
    println!("{title}");
    for row in &section.rows {
        println!("{} | {} | {}", row.code, row.name, ils(row.amount));
    }
    println!("סה\"כ {title}: {}", ils(section.total));
}

fn print_unclassified(section: &Section) {
    if section.rows.is_empty() {
        return;
    }
    println!("חשבונות לא מסווגים (ללא סעיף דוח, אינם נכללים בסיכומים)");
    for row in &section.rows {
        println!("{} | {} | {}", row.code, row.name, balance_text(row.amount));
    }
}

fn print_customer_balance(book: &BookDb, customer: i64) -> Result<(), CliError> {
    let name = book.find_customer(customer)?.customer.name;
    let items = book.open_items(Some(customer), None)?;
    let credits = book.credits(Some(customer), None)?;
    let total = balance(&items, &credits)?;
    println!("יתרת לקוח {name}, לפי כל המסמכים והקבלות שנקלטו");
    for credit in credits {
        println!("מסמכים פתוחים: {}", ils(balance(&items, &[])?));
        println!("זיכוי לקוח: {}", ils(-credit.amount));
    }
    println!("יתרה פתוחה: {}", ils(total));
    Ok(())
}

fn print_supplier_balance(book: &BookDb, as_of: NaiveDate) -> Result<(), CliError> {
    let balances = book.supplier_balances(as_of)?;
    println!("יתרות ספקים נכון לתאריך {as_of}");
    if balances.is_empty() {
        println!("לא נמצאו חשבוניות פתוחות");
    }
    for supplier in balances {
        println!("{} | יתרה {}", supplier.name, ils(supplier.balance));
        for invoice in supplier.invoices {
            let paid = supplier
                .paid
                .get(&invoice.number)
                .map(|&paid| format!(" | שולם {}", ils(paid)))
                .unwrap_or_default();
            println!(
                "    {} מספר {} | {} | {}{paid}",
                auden_core::expense::LABEL,
                invoice.number,
                invoice.content.date,
                ils(invoice.totals.total),
            );
        }
        for purchase in supplier.purchases {
            println!(
                "    {} מספר {} | {} | {}",
                purchase.kind.label(),
                purchase.number,
                purchase.date,
                ils(purchase.total),
            );
        }
    }
    Ok(())
}

fn print_aging(book: &BookDb, as_of: NaiveDate) -> Result<(), CliError> {
    let items = book.open_items(None, Some(as_of))?;
    let report = aging(&items, &book.credits(None, Some(as_of))?, as_of)?;

    println!("דוח גיול יתרות נכון לתאריך {as_of}");
    let headers: Vec<&str> = Bucket::ALL.iter().map(|bucket| bucket.label()).collect();
    println!("לקוח | {} | סה\"כ", headers.join(" | "));
    for (customer, amounts) in report.rows {
        let name = book.find_customer(customer)?.customer.name;
        println!("{name} | {}", aged_columns(amounts));
    }
    for credit in report.credits {
        let name = book.find_customer(credit.customer)?.customer.name;
        let empty = " |".repeat(Bucket::ALL.len());
        println!("{name} - זיכוי לקוח{empty} | {}", ils(-credit.amount));
    }
    let net = AgedAmounts {
        total: report.balance,
        ..report.totals
    };
    println!("סה\"כ | {}", aged_columns(net));
    Ok(())
}

fn print_checks(book: &BookDb, period: Period) -> Result<(), CliError> {
    let report = book.cheque_report(period.from(), period.to())?;
    println!(
        "צ'קים לפי תאריך פרעון לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    println!("צ'קים שחזרו או בוטלו אינם נכללים בסיכומים");
    for month in &report.months {
        println!(
            "{} - {:02}/{}",
            month.direction.label(),
            month.month,
            month.year
        );
        println!("תאריך פרעון | מספר | בנק | סניף | לקוח/מוטב | סכום | מצב");
        for cheque in &month.cheques {
            println!(
                "{} | {} | {} | {} | {} | {} | {}",
                cheque.due,
                cheque.number,
                cheque.bank,
                cheque.branch,
                cheque.party,
                ils(cheque.amount),
                cheque.status.label(),
            );
        }
        println!("סה\"כ לחודש: {}", ils(month.total));
    }
    println!("סה\"כ צ'קים שהתקבלו: {}", ils(report.received_total));
    println!("סה\"כ צ'קים שהונפקו: {}", ils(report.issued_total));
    Ok(())
}

fn print_open_docs(book: &BookDb, customer: Option<i64>) -> Result<(), CliError> {
    let entries = book.open_entries(customer, None)?;
    println!("מסמכים פתוחים, לפי כל המסמכים והקבלות שנקלטו");
    println!("לקוח | מסמך | תאריך | סה\"כ | שולם | זוכה | יתרה פתוחה");
    for entry in &entries {
        let name = book.find_customer(entry.item.customer)?.customer.name;
        println!(
            "{name} | {} {} | {} | {}",
            entry.kind.label(),
            entry.number,
            entry.item.date,
            open_columns(entry)
        );
    }
    let items: Vec<_> = entries.iter().map(|entry| entry.item).collect();
    println!("סה\"כ יתרה פתוחה: {}", ils(balance(&items, &[])?));
    Ok(())
}

fn print_due_docs(book: &BookDb, as_of: NaiveDate) -> Result<(), CliError> {
    let due = due_documents(&book.open_entries(None, Some(as_of))?, as_of);
    println!("מסמכים לתשלום, מועד פירעון עד {as_of}");
    println!("מועד פירעון | ימי פיגור | לקוח | מסמך | תאריך | סה\"כ | שולם | זוכה | יתרה פתוחה");
    for (entry, days) in &due {
        let name = book.find_customer(entry.item.customer)?.customer.name;
        println!(
            "{} | {days} | {name} | {} {} | {} | {}",
            entry.item.due_date(),
            entry.kind.label(),
            entry.number,
            entry.item.date,
            open_columns(entry)
        );
    }
    let items: Vec<_> = due.iter().map(|(entry, _)| entry.item).collect();
    println!("סה\"כ לתשלום: {}", ils(balance(&items, &[])?));
    Ok(())
}

fn open_columns(entry: &OpenEntry) -> String {
    [entry.total, entry.paid, entry.credited, entry.item.balance]
        .map(ils)
        .join(" | ")
}

fn print_debt_aging(book: &BookDb, as_of: NaiveDate) -> Result<(), CliError> {
    let items = book.open_items(None, Some(as_of))?;
    let report = monthly_aging(&items, &book.credits(None, Some(as_of))?, as_of)
        .map_err(StoreError::from)?;

    println!("גיול חובות לפי חודשים נכון לתאריך {as_of}");
    let headers: Vec<&str> = Bucket::ALL.iter().map(|bucket| bucket.label()).collect();
    println!("חודש המסמך | {} | סה\"כ", headers.join(" | "));
    for ((year, month), amounts) in report.rows {
        println!("{year:04}-{month:02} | {}", aged_columns(amounts));
    }
    println!("סה\"כ חובות | {}", aged_columns(report.totals));
    println!("זיכוי לקוחות: {}", ils(-report.credit));
    println!("סה\"כ יתרות לקוחות: {}", ils(report.balance));
    Ok(())
}

fn print_vat(book: &BookDb, period: Period) -> Result<(), CliError> {
    let entries = book.list_entries(period.from(), period.to())?;
    let report = vat_report(
        &book.list_accounts()?,
        &book.list_sort_codes()?,
        book.vat_accounts()?,
        &entries,
        period,
    )
    .map_err(StoreError::from)?;

    println!("דוח מע\"מ לתקופה {} עד {}", period.from(), period.to());
    println!("עסקאות חייבות: {}", ils(report.taxable_sales));
    println!("מע\"מ עסקאות: {}", ils(report.output_vat));
    println!("עסקאות פטורות: {}", ils(report.exempt_sales));
    println!("תשומות: {}", ils(report.inputs));
    println!("מע\"מ תשומות: {}", ils(report.input_vat));
    println!("תשומות ציוד: {}", ils(report.equipment_inputs));
    println!("מע\"מ תשומות ציוד: {}", ils(report.equipment_input_vat));
    if report.net < 0 {
        let refund = format_agorot(report.net);
        println!("מע\"מ להחזר: {} ₪", refund.trim_start_matches('-'));
    } else {
        println!("מע\"מ לתשלום: {}", ils(report.net));
    }
    let missing = book.unallocated_inputs(period)?;
    if missing.count > 0 {
        println!(
            "תשומות מעל הסף בלי מספר הקצאה: {} חשבוניות, מע\"מ {}",
            missing.count,
            ils(missing.vat)
        );
        let net = report.net.saturating_add(missing.vat);
        if net < 0 {
            let refund = format_agorot(net);
            println!(
                "מע\"מ להחזר אם לא ינוכו: {} ₪",
                refund.trim_start_matches('-')
            );
        } else {
            println!("מע\"מ לתשלום אם לא ינוכו: {}", ils(net));
        }
    }
    Ok(())
}

fn month_report(book: &BookDb, year: i32, month: u32) -> Result<(Period, VatReport), CliError> {
    let period = vat_period(year, Some(month)).map_err(StoreError::from)?;
    let report = vat_report(
        &book.list_accounts()?,
        &book.list_sort_codes()?,
        book.vat_accounts()?,
        &book.list_entries(period.from(), period.to())?,
        period,
    )
    .map_err(StoreError::from)?;
    Ok((period, report))
}

fn print_vat_comparative(
    book: &BookDb,
    year: i32,
    month: u32,
    against: Against,
) -> Result<(), CliError> {
    let (other_year, other_month) = against.of(year, month).map_err(StoreError::from)?;
    let (period, current) = month_report(book, year, month)?;
    let (other_period, compared) = month_report(book, other_year, other_month)?;
    let columns = compare_vat(&current, &compared).map_err(StoreError::from)?;

    println!(
        "דוח מע\"מ השוואתי לתקופה {} עד {} מול {} עד {}",
        period.from(),
        period.to(),
        other_period.from(),
        other_period.to()
    );
    let labels = columns.map(|column| column.label).join(" | ");
    println!("שורה | {labels}");
    println!(
        "תקופה נוכחית | {}",
        columns.map(|column| ils(column.current)).join(" | ")
    );
    println!(
        "תקופת השוואה | {}",
        columns.map(|column| ils(column.compared)).join(" | ")
    );
    println!(
        "הפרש | {}",
        columns
            .map(|column| signed_ils(column.difference))
            .join(" | ")
    );
    Ok(())
}

fn signed_ils(agorot: i64) -> String {
    let plus = if agorot > 0 { "+" } else { "" };
    format!("{plus}{}", ils(agorot))
}

fn print_vat_summary(book: &BookDb, year: i32, month: u32) -> Result<(), CliError> {
    let to = vat_period(year, Some(month))
        .map_err(StoreError::from)?
        .to();
    let from = vat_period(year, Some(1)).map_err(StoreError::from)?.from();
    let summary = vat_summary(
        &book.list_accounts()?,
        &book.list_sort_codes()?,
        book.vat_accounts()?,
        &book.list_entries(from, to)?,
        year,
        month,
    )
    .map_err(StoreError::from)?;

    println!("דוח יתרות מע\"מ מצטבר לתקופה {from} עד {to}");
    println!("חודש | עסקאות חייבות | מע\"מ עסקאות | מע\"מ תשומות | מע\"מ תשומות ציוד | יתרת מע\"מ");
    let row = |report: &VatReport| {
        [
            report.taxable_sales,
            report.output_vat,
            report.input_vat,
            report.equipment_input_vat,
            report.net,
        ]
        .map(ils)
        .join(" | ")
    };
    for (month, report) in &summary.months {
        println!("{year:04}-{month:02} | {}", row(report));
    }
    println!("מצטבר | {}", row(&summary.total));
    Ok(())
}

fn print_sales(book: &BookDb, by: SalesBy, period: Period) -> Result<(), CliError> {
    let sales = book.sales(period)?;
    let title = match by {
        SalesBy::Month => "חודש",
        SalesBy::Customer => "לקוח",
        SalesBy::Item => "פריט",
    };
    println!(
        "דוח מכירות לפי {title} לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    match by {
        SalesBy::Month => print_sales_by_month(&sales)?,
        SalesBy::Customer => print_sales_by_customer(book, &sales)?,
        SalesBy::Item => print_sales_by_item(book, &sales)?,
    }
    Ok(())
}

fn print_sales_by_month(sales: &[Sale]) -> Result<(), CliError> {
    println!("חודש | מספר מסמכים | סה\"כ לפני מע\"מ | מע\"מ | סה\"כ");
    for row in by_month(sales)? {
        println!(
            "{:04}-{:02} | {} | {} | {} | {}",
            row.year,
            row.month,
            row.totals.documents,
            ils(row.totals.net),
            ils(row.totals.vat),
            ils(row.totals.total),
        );
    }
    let all = totals(sales)?;
    println!(
        "סה\"כ | {} | {} | {} | {}",
        all.documents,
        ils(all.net),
        ils(all.vat),
        ils(all.total)
    );
    Ok(())
}

fn print_sales_by_customer(book: &BookDb, sales: &[Sale]) -> Result<(), CliError> {
    println!("לקוח | סה\"כ כולל מע\"מ | אחוז מהמכירות");
    for row in by_customer(sales)? {
        let name = book.find_customer(row.customer)?.customer.name;
        let share = row.share.map_or_else(|| "-".to_owned(), percent);
        println!("{name} | {} | {share}", ils(row.total));
    }
    println!("סה\"כ | {} |", ils(totals(sales)?.total));
    Ok(())
}

fn print_sales_by_item(book: &BookDb, sales: &[Sale]) -> Result<(), CliError> {
    let report = by_item(sales)?;
    println!("מספר פריט | שם הפריט | כמות | סכום לפני מע\"מ");
    for row in report.rows {
        let (number, name) = match row.item {
            Some(number) => (number.to_string(), book.find_item(number)?.name),
            None => (String::new(), "ללא כרטיס פריט".to_owned()),
        };
        // A period may hold more returns by credit note than sales.
        let sign = if row.quantity < 0 { "-" } else { "" };
        let quantity = format_quantity(row.quantity.abs());
        println!("{number} | {name} | {sign}{quantity} | {}", ils(row.amount));
    }
    if report.unallocated != 0 {
        println!(
            " | זיכויים לפי סכום, ללא שיוך לפריט | | {}",
            ils(report.unallocated)
        );
    }
    println!("סה\"כ | | | {}", ils(report.total));
    Ok(())
}

fn print_profit(book: &BookDb, by: ProfitBy, period: Period) -> Result<(), CliError> {
    let documents = book.profit_documents(period)?;
    let title = match by {
        ProfitBy::Doc => "למסמכים",
        ProfitBy::Item => "לפי פריטים",
        ProfitBy::Customer => "לפי לקוחות",
    };
    println!(
        "דוח רווח {title} לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    match by {
        ProfitBy::Doc => {
            println!("תאריך | מסמך | הכנסה | עלות | רווח");
            let report = profit::by_document(&documents);
            for ((date, label, number), row) in &report.rows {
                println!("{date} | {label} {number} | {}", profit_columns(*row));
            }
            print_profit_total("סה\"כ | ", &report);
        }
        ProfitBy::Item => {
            println!("מספר פריט | שם הפריט | הכנסה | עלות | רווח");
            let report = profit::by_item(&documents);
            for &(number, row) in &report.rows {
                let name = book.find_item(number)?.name;
                println!("{number} | {name} | {}", profit_columns(row));
            }
            if report.unallocated != 0 {
                println!(
                    " | זיכויים לפי סכום, ללא שיוך לפריט | {} | |",
                    ils(report.unallocated)
                );
            }
            print_profit_total("סה\"כ | ", &report);
        }
        ProfitBy::Customer => {
            println!("לקוח | הכנסה | עלות | רווח");
            let report = profit::by_customer(&documents);
            for &(customer, row) in &report.rows {
                let name = book.find_customer(customer)?.customer.name;
                println!("{name} | {}", profit_columns(row));
            }
            print_profit_total("סה\"כ", &report);
        }
    }
    Ok(())
}

fn print_profit_total<K>(label: &str, report: &ProfitReport<K>) {
    println!("{label} | {}", profit_columns(report.total));
    if report.missing.is_empty() {
        return;
    }
    println!("שורות ללא עלות (אינן נכללות בסיכומים)");
    println!("מסמך | שורה | הכנסה");
    for line in &report.missing {
        println!(
            "{} {} | {} | {}",
            line.label,
            line.number,
            line.line_no,
            ils(line.revenue)
        );
    }
}

fn profit_columns(row: Profit) -> String {
    format!(
        "{} | {} | {}",
        ils(row.revenue),
        ils(row.cost),
        ils(row.profit())
    )
}

/// Basis points as a percentage with two decimals.
fn percent(basis_points: i64) -> String {
    let sign = if basis_points < 0 { "-" } else { "" };
    let value = basis_points.unsigned_abs();
    format!("{sign}{}.{:02}%", value / 100, value % 100)
}

fn aged_columns(amounts: AgedAmounts) -> String {
    let columns: Vec<String> = Bucket::ALL
        .iter()
        .map(|&bucket| amounts.get(bucket))
        .chain([amounts.total])
        .map(ils)
        .collect();
    columns.join(" | ")
}

fn ils(agorot: i64) -> String {
    format!("{} ₪", format_agorot(agorot))
}

/// The amount without a sign, followed by its direction.
fn balance_text(balance: i64) -> String {
    let amount = format_agorot(balance).trim_start_matches('-').to_owned();
    match balance_side(balance) {
        Some(side) => format!("{amount} ₪ {}", side.label()),
        None => format!("{amount} ₪"),
    }
}

fn print_card_match(book: &BookDb, code: u32, to: NaiveDate) -> Result<(), CliError> {
    let table = book.card_match_table(code, to)?;
    println!("התאמת כרטסת חשבון {code} נכון ל-{to}");
    println!("{}", table.headers.join(" | "));
    for row in table.rows {
        let cells: Vec<String> = row
            .cells
            .into_iter()
            .map(|cell| match cell {
                Cell::Text(text) | Cell::Code(text) => text,
                Cell::Money(agorot) => ils(agorot),
                Cell::Empty => String::new(),
            })
            .collect();
        println!("{}", cells.join(" | "));
    }
    Ok(())
}

fn print_bank_recon(book: &BookDb, account: &str, to: NaiveDate) -> Result<(), CliError> {
    let report = book.bank_reconciliation(parse_bank_account(account)?, to)?;
    println!("התאמת בנק {account} נכון ל-{to}");
    println!("יתרה בספרים: {}", format_agorot(report.book_balance));
    println!("יתרה בדף הבנק: {}", format_agorot(report.statement_balance));
    println!(
        "הפרש (ספרים פחות בנק): {}",
        format_agorot(report.difference().map_err(StoreError::from)?)
    );
    println!(
        "מתוכו לא מוסבר בתנועות הלא מותאמות: {}",
        format_agorot(report.unexplained().map_err(StoreError::from)?)
    );
    println!("תנועות בספרים שלא הותאמו: {}", report.unmatched_book.len());
    for line in &report.unmatched_book {
        println!(
            "{} | {} | {} | {} | {}",
            line.id,
            line.date,
            format_agorot(line.amount),
            line.reference,
            line.description,
        );
    }
    println!(
        "שורות בדף הבנק שלא הותאמו: {}",
        report.unmatched_statement.len()
    );
    for row in &report.unmatched_statement {
        println!(
            "{} | {} | {} | {} | {}",
            row.id,
            row.date,
            format_agorot(row.amount),
            row.reference,
            row.description,
        );
    }
    Ok(())
}

/// One row per journal line that matches. Drafts are searched too and marked by their status.
fn print_found_entries(
    book: &BookDb,
    account: Option<u32>,
    search: &SearchArgs,
) -> Result<(), CliError> {
    let period = search.period.period()?;
    let filter = search.filter()?;
    let accounts = book.list_accounts()?;
    if let Some(code) = account
        && !accounts.iter().any(|known| known.code == code)
    {
        return Err(StoreError::AccountNotFound(code).into());
    }
    let sorted: Option<Vec<u32>> = search.sort_code.map(|sort_code| {
        accounts
            .iter()
            .filter(|known| known.sort_code == Some(sort_code))
            .map(|known| known.code)
            .collect()
    });

    println!("איתור תנועות לתקופה {} עד {}", period.from(), period.to());
    println!("תאריך | אסמכתא | מספר | מצב | חשבון | תיאור | חובה | זכות");
    let mut found = 0;
    for entry in book.list_entries(period.from(), period.to())? {
        for line in &entry.lines {
            if account.is_some_and(|code| code != line.account)
                || sorted
                    .as_ref()
                    .is_some_and(|codes| !codes.contains(&line.account))
                || !filter.matches(&entry.reference, &entry.description, line.amount)
            {
                continue;
            }
            let (debit, credit) = match line.side {
                Side::Debit => (ils(line.amount), String::new()),
                Side::Credit => (String::new(), ils(line.amount)),
            };
            println!(
                "{} | {} | {} | {} | {} | {} | {debit} | {credit}",
                entry.date,
                entry.reference,
                entry.number,
                entry.status.label(),
                line.account,
                entry.description,
            );
            found += 1;
        }
    }
    println!("נמצאו {found} תנועות");
    Ok(())
}

/// Statement rows of one bank account or of all of them. The sort code is that of the
/// bookkeeping account of the bank account.
fn print_found_bank_rows(
    book: &BookDb,
    account: Option<&str>,
    search: &SearchArgs,
) -> Result<(), CliError> {
    let period = search.period.period()?;
    let filter = search.filter()?;
    let wanted = account.map(parse_bank_account).transpose()?;
    let mut cards = book.list_bank_accounts()?;
    if let Some(wanted) = wanted {
        cards.retain(|card| card.account == wanted);
        if cards.is_empty() {
            return Err(StoreError::from(DepositError::UnknownBankAccount).into());
        }
    }
    if let Some(sort_code) = search.sort_code {
        let accounts = book.list_accounts()?;
        cards.retain(|card| {
            accounts
                .iter()
                .any(|known| known.code == card.ledger && known.sort_code == Some(sort_code))
        });
    }

    println!(
        "איתור תנועות בדפי הבנק לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    println!("מזהה | תאריך | בנק | סניף | חשבון | אסמכתא | תיאור | חובה | זכות | מותאמת");
    let mut found = 0;
    for card in cards {
        let bank = card.account;
        for row in book.bank_page(bank, period.from(), period.to())? {
            // One of the two is always zero.
            if !filter.matches(&row.reference, &row.description, row.debit + row.credit) {
                continue;
            }
            let [debit, credit] = [row.debit, row.credit].map(|amount| {
                if amount == 0 {
                    String::new()
                } else {
                    ils(amount)
                }
            });
            println!(
                "{} | {} | {} | {} | {} | {} | {} | {debit} | {credit} | {}",
                row.id,
                row.value_date,
                bank.bank,
                bank.branch,
                bank.number,
                row.reference,
                row.description,
                if row.matched { "כן" } else { "לא" },
            );
            found += 1;
        }
    }
    println!("נמצאו {found} תנועות");
    Ok(())
}

/// A percentage between 0 and 100 with up to two decimals, in basis points.
fn parse_percent(text: &str) -> Result<u32, CliError> {
    let rate: WithholdingRate = u16::try_from(parse_agorot(text)?)
        .ok()
        .and_then(|value| WithholdingRate::from_hundredths(value).ok())
        .ok_or_else(|| StoreError::from(CustomerError::WithholdingRate(text.to_owned())))?;
    Ok(rate.hundredths().into())
}

/// The turnover of a month is the net credit of the income accounts in the journal.
fn print_advances(book: &BookDb, year: i32, month: u32, rate: u32) -> Result<(), CliError> {
    let accounts = book.list_accounts()?;
    println!(
        "דוח מקדמות למס הכנסה לפי מחזור, שנת {year} עד חודש {month}, שיעור {}",
        percent(rate.into())
    );
    println!("חודש | מחזור | מקדמה");
    vat_period(year, Some(month)).map_err(StoreError::from)?;
    let (mut turnover_total, mut due_total) = (0, 0);
    for current in 1..=month {
        let period = vat_period(year, Some(current)).map_err(StoreError::from)?;
        let entries = book.list_entries(period.from(), period.to())?;
        let balances = trial_balance(&accounts, &entries, period).map_err(StoreError::from)?;
        let turnover: i64 = accounts
            .iter()
            .zip(&balances.rows)
            .filter(|(account, _)| account.kind == AccountType::Income)
            .map(|(_, row)| -row.balance)
            .sum();
        let due = advance(turnover, rate).map_err(StoreError::from)?;
        turnover_total += turnover;
        due_total += due;
        println!("{year:04}-{current:02} | {} | {}", ils(turnover), ils(due));
    }
    println!("סה\"כ | {} | {}", ils(turnover_total), ils(due_total));
    Ok(())
}

fn print_purchases(book: &BookDb, period: Period) -> Result<(), CliError> {
    let mut rows = Vec::new();
    for invoice in book.list_expense_invoices(period.from(), period.to())? {
        rows.push((
            invoice.content.date,
            auden_core::expense::LABEL,
            invoice.number,
            invoice.content.supplier,
            [
                invoice.totals.subtotal,
                invoice.totals.vat,
                invoice.totals.total,
            ],
        ));
    }
    for purchase in book.purchases(period.to())? {
        if purchase.date >= period.from() {
            rows.push((
                purchase.date,
                purchase.kind.label(),
                purchase.number,
                purchase.supplier,
                [
                    purchase.goods + purchase.expenses,
                    purchase.vat,
                    purchase.total,
                ],
            ));
        }
    }
    rows.sort_by_key(|row| (row.0, row.1, row.2));

    println!("דוח קניות לתקופה {} עד {}", period.from(), period.to());
    println!("תאריך | מסמך | ספק | לפני מע\"מ | מע\"מ | סה\"כ");
    let mut totals = [0_i64; 3];
    for (date, label, number, supplier, amounts) in rows {
        let name = book.find_customer(supplier)?.customer.name;
        for (total, amount) in totals.iter_mut().zip(amounts) {
            *total += amount;
        }
        println!(
            "{date} | {label} {number} | {name} | {}",
            amounts.map(ils).join(" | ")
        );
    }
    println!("סה\"כ | | | {}", totals.map(ils).join(" | "));
    Ok(())
}

/// Open documents less unallocated receipts, plus the cheques that are not due yet.
fn print_collections(book: &BookDb, as_of: NaiveDate) -> Result<(), CliError> {
    let mut customers = BTreeMap::<i64, [i64; 3]>::new();
    for item in book.open_items(None, Some(as_of))? {
        customers.entry(item.customer).or_default()[0] += item.balance;
    }
    for credit in book.credits(None, Some(as_of))? {
        customers.entry(credit.customer).or_default()[1] -= credit.amount;
    }
    for (customer, amount) in book.deferred_cheques(as_of)? {
        customers.entry(customer).or_default()[2] += amount;
    }

    println!("דוח סכומים לגביה לפי לקוחות נכון לתאריך {as_of}");
    println!("לקוח | מסמכים פתוחים | זיכוי לקוח | צ'קים דחויים | סה\"כ לגביה");
    let mut totals = [0_i64; 4];
    for (customer, [open, credit, cheques]) in customers {
        let amounts = [open, credit, cheques, open + credit + cheques];
        if amounts == [0; 4] {
            continue;
        }
        for (total, amount) in totals.iter_mut().zip(amounts) {
            *total += amount;
        }
        let name = book.find_customer(customer)?.customer.name;
        println!("{name} | {}", amounts.map(ils).join(" | "));
    }
    println!("סה\"כ | {}", totals.map(ils).join(" | "));
    Ok(())
}

fn print_system_1000(book: &BookDb, file: &Path, as_of: NaiveDate) -> Result<(), CliError> {
    let (answers, invalid) = parse_tax_response(&std::fs::read_to_string(file)?);
    let cards = book.list_customers()?;

    println!("מערכת 1000: סיכום קליטה לתאריך {as_of} (הכרטיסים לא עודכנו)");
    println!("מספר זהות | ספק | ניכוי בכרטיס | ניכוי בקובץ | בתוקף עד | מצב");
    let [mut matched, mut changed, mut expired, mut unknown] = [0_u32; 4];
    for answer in &answers {
        let found: Vec<_> = cards
            .iter()
            .filter(|card| {
                card.customer.kind != CardKind::Customer
                    && card.customer.tax_id.as_ref() == Some(&answer.tax_id)
            })
            .collect();
        let row = |name: &str, current: &str, state: &str| {
            println!(
                "{} | {name} | {current} | {} | {} | {state}",
                answer.tax_id.as_str(),
                percent(answer.withholding.hundredths().into()),
                answer.valid_until,
            );
        };
        if found.is_empty() {
            unknown += 1;
            row("", "", "ספק לא נמצא");
        }
        for card in found {
            let current = card.customer.withholding;
            let state = if answer.valid_until < as_of {
                expired += 1;
                "תאריך סיום לא בתוקף"
            } else if current == answer.withholding {
                matched += 1;
                "תקין"
            } else {
                changed += 1;
                "לעדכון"
            };
            row(
                &card.customer.name,
                &percent(current.hundredths().into()),
                state,
            );
        }
    }
    println!("תקינים: {matched}");
    println!("לעדכון: {changed}");
    println!("לא בתוקף: {expired}");
    println!("לא נמצאו: {unknown}");
    println!("שורות שגויות: {}", invalid.len());
    for line in invalid {
        println!("שורה {line}");
    }
    Ok(())
}

fn print_sort_code_index(book: &BookDb) -> Result<(), CliError> {
    let accounts = book.list_accounts()?;
    let sort_codes = book.list_sort_codes()?;
    println!("דוח אינדקס קודי מיון");
    println!("קוד | שם | סוג מע\"מ | שיעור מע\"מ | מספר חשבונות");
    for sort_code in &sort_codes {
        let used = accounts
            .iter()
            .filter(|account| account.sort_code == Some(sort_code.code))
            .count();
        println!(
            "{} | {} | {} | {} | {used}",
            sort_code.code,
            sort_code.name,
            sort_code.class.label(),
            percent(sort_code.vat_rate.into()),
        );
    }
    println!("סה\"כ קודי מיון: {}", sort_codes.len());
    Ok(())
}

fn print_account_index(book: &BookDb, to: NaiveDate) -> Result<(), CliError> {
    let from = NaiveDate::from_ymd_opt(to.year(), 1, 1).unwrap_or(to);
    let report = book.opened_trial_balance(Period::new(from, to)?)?;
    let accounts = book.list_accounts()?;
    println!("דוח אינדקס כרטיסי חשבון נכון לתאריך {to}");
    println!("חשבון | שם החשבון | סוג | קוד מיון | יתרה");
    for (account, (_, row)) in accounts.iter().zip(&report.rows) {
        let sort_code = account
            .sort_code
            .map(|code| code.to_string())
            .unwrap_or_default();
        println!(
            "{} | {} | {} | {sort_code} | {}",
            account.code,
            account.name,
            account.kind.label(),
            balance_text(row.balance),
        );
    }
    println!("סה\"כ חשבונות: {}", accounts.len());
    Ok(())
}

fn print_continuity(book: &BookDb, year: i32) -> Result<(), CliError> {
    println!("דוח רציפות אסמכתאות לשנת {year}");
    println!("סוג מסמך | ראשון | אחרון | כמות | חסרים");
    for series in book.number_series(year)? {
        let missing: Vec<String> = missing_numbers(&series.within, &series.all)
            .into_iter()
            .map(|(first, last)| {
                if first == last {
                    first.to_string()
                } else {
                    format!("{first}-{last}")
                }
            })
            .collect();
        println!(
            "{} | {} | {} | {} | {}",
            series.label,
            series.within.iter().min().copied().unwrap_or_default(),
            series.within.iter().max().copied().unwrap_or_default(),
            series.within.len(),
            if missing.is_empty() {
                "אין".to_owned()
            } else {
                missing.join(", ")
            },
        );
    }
    Ok(())
}

fn print_interest(
    book: &BookDb,
    code: u32,
    period: Period,
    debit_rate: u32,
    credit_rate: u32,
) -> Result<(), CliError> {
    let account = book
        .list_accounts()?
        .into_iter()
        .find(|account| account.code == code)
        .ok_or(StoreError::AccountNotFound(code))?;
    let ledger = book.ledger(code, period)?;
    let report = interest(&ledger, period, debit_rate, credit_rate).map_err(StoreError::from)?;

    println!(
        "דוח חישוב ריבית לחשבון {code} {} לתקופה {} עד {}",
        account.name,
        period.from(),
        period.to()
    );
    println!(
        "ריבית שנתית: חובה {}, זכות {}",
        percent(debit_rate.into()),
        percent(credit_rate.into())
    );
    println!("יתרת פתיחה: {}", balance_text(ledger.opening));
    println!("מתאריך | ימים | יתרה");
    for span in report.spans {
        println!(
            "{} | {} | {}",
            span.from,
            span.days,
            balance_text(span.balance)
        );
    }
    println!("ריבית חובה: {}", ils(report.debit));
    println!("ריבית זכות: {}", ils(report.credit));
    Ok(())
}

fn print_drafts(book: &BookDb, period: Period) -> Result<(), CliError> {
    let mut entries = book.list_entries(period.from(), period.to())?;
    entries.retain(|entry| entry.status == EntryStatus::Draft);

    println!(
        "דוח פקודות יומן בטיוטא לתקופה {} עד {}",
        period.from(),
        period.to()
    );
    println!("תאריך | אסמכתא | מספר | תיאור | חשבון | חובה | זכות");
    let (mut debit_total, mut credit_total) = (0, 0);
    for entry in &entries {
        for line in &entry.lines {
            let (debit, credit) = match line.side {
                Side::Debit => {
                    debit_total += line.amount;
                    (ils(line.amount), String::new())
                }
                Side::Credit => {
                    credit_total += line.amount;
                    (String::new(), ils(line.amount))
                }
            };
            println!(
                "{} | {} | {} | {} | {} | {debit} | {credit}",
                entry.date, entry.reference, entry.number, entry.description, line.account,
            );
        }
    }
    println!(
        "סה\"כ פקודות: {} | חובה {} | זכות {}",
        entries.len(),
        ils(debit_total),
        ils(credit_total)
    );
    Ok(())
}
