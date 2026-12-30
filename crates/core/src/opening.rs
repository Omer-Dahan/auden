//! Opening balances (יתרות פתיחה) per account and fiscal year.
//!
//! A year's opening balances are either typed in, or carried from the previous year once it is
//! closed. Typed balances replace everything posted before that year.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::account::{Account, AccountType, Side};
use crate::journal::{EntryStatus, JournalEntry, JournalError, Totals, account_totals};
use crate::money::format_agorot;
use crate::report::{Period, balance_side};

/// Account code to balance (debit minus credit), in agorot.
pub type Balances = BTreeMap<u32, i64>;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpeningError {
    #[error(
        "יתרות הפתיחה לשנת {year} אינן מאוזנות: חובה {}, זכות {}, הפרש {}",
        format_agorot(*debit),
        format_agorot(*credit),
        format_agorot((debit - credit).abs())
    )]
    Unbalanced { year: i32, debit: i64, credit: i64 },
    #[error("יתרת פתיחה לא יכולה להיות שלילית, יש לבחור צד חובה או זכות")]
    NegativeAmount,
    #[error("שנה לא תקינה: {0}")]
    InvalidYear(i32),
    #[error("יתרות הפתיחה לשנת {0} מועברות מהשנה הקודמת שנסגרה, לא ניתן להזין אותן")]
    CarriedYear(i32),
    #[error("לשנת {0} כבר הוזנו יתרות פתיחה, לא ניתן לסגור את השנה שלפניה")]
    NextYearTyped(i32),
    #[error("חשבון הרווח לסגירה חייב להיות חשבון הון: {0}")]
    ProfitAccount(u32),
    #[error("שנת {0} כבר סגורה, כדי לשנות את הסגירה יש לפתוח אותה מחדש")]
    AlreadyClosed(i32),
    #[error("אי אפשר לסגור את שנת {year}, יש בה טיוטות (מזהים {ids}). יש לקלוט או למחוק אותן")]
    OpenDrafts { year: i32, ids: String },
    #[error("שנת {0} אינה סגורה")]
    NotClosed(i32),
    #[error("שנת {0} סגורה, יש לפתוח אותה לפני פתיחת שנה מוקדמת ממנה")]
    LaterYearClosed(i32),
    #[error("חובה לציין סיבה לפתיחת השנה")]
    EmptyReason,
    #[error("חובה לציין את שם המשתמש")]
    EmptyUser,
    #[error(transparent)]
    Journal(#[from] JournalError),
}

/// Where the balances at the start of a fiscal year come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Typed(Balances),
    /// The previous year is closed: income and expense accounts are emptied into this one.
    Closed {
        profit_account: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearOpening {
    pub year: i32,
    /// First day of the fiscal year.
    pub start: NaiveDate,
    pub source: Source,
}

/// The first day of the fiscal year named after the calendar year it begins in.
pub fn year_start(year: i32, start_month: u32) -> Result<NaiveDate, OpeningError> {
    NaiveDate::from_ymd_opt(year, start_month, 1).ok_or(OpeningError::InvalidYear(year))
}

fn add(sum: i64, value: i64) -> Result<i64, JournalError> {
    sum.checked_add(value).ok_or(JournalError::Overflow)
}

/// Debit and credit sums of a set of balances.
pub fn balance_totals(balances: &Balances) -> Result<Totals, JournalError> {
    let mut totals = Totals::default();
    for &balance in balances.values() {
        match balance_side(balance) {
            Some(Side::Debit) => totals.debit = add(totals.debit, balance)?,
            Some(Side::Credit) => totals.credit = add(totals.credit, -balance)?,
            None => {}
        }
    }
    Ok(totals)
}

/// Adds the movements of the open entries dated `from` up to, not including, `before`.
fn add_movements(
    balances: &mut Balances,
    entries: &[JournalEntry],
    from: NaiveDate,
    before: NaiveDate,
) -> Result<(), JournalError> {
    let within: Vec<JournalEntry> = entries
        .iter()
        .filter(|entry| entry.date >= from && entry.date < before)
        .cloned()
        .collect();
    for (code, totals) in account_totals(&within)? {
        let balance = balances.entry(code).or_default();
        *balance = add(*balance, totals.debit - totals.credit)?;
    }
    Ok(())
}

/// The balances brought into `period`. `years` must be in ascending order, and `entries` must
/// hold the whole history up to the end of the period.
pub fn opening_balances(
    accounts: &[Account],
    entries: &[JournalEntry],
    years: &[YearOpening],
    period: Period,
) -> Result<Balances, OpeningError> {
    let from = period.from();
    // Books that begin inside the period still open with their typed balances.
    let first_typed = years.first().filter(|first| {
        matches!(first.source, Source::Typed(_))
            && first.start > from
            && first.start <= period.to()
            && !entries
                .iter()
                .any(|entry| entry.status == EntryStatus::Open && entry.date < first.start)
    });
    let as_of = first_typed.map_or(from, |first| first.start);

    let mut balances = Balances::new();
    let mut counted = NaiveDate::MIN;
    for year in years.iter().filter(|year| year.start <= as_of) {
        match &year.source {
            Source::Typed(typed) => {
                let totals = balance_totals(typed)?;
                if totals.debit != totals.credit {
                    return Err(OpeningError::Unbalanced {
                        year: year.year,
                        debit: totals.debit,
                        credit: totals.credit,
                    });
                }
                balances = typed.clone();
            }
            Source::Closed { profit_account } => {
                add_movements(&mut balances, entries, counted, year.start)?;
                let mut profit = 0;
                for account in accounts {
                    if matches!(account.kind, AccountType::Income | AccountType::Expense) {
                        profit = add(profit, balances.remove(&account.code).unwrap_or(0))?;
                    }
                }
                let balance = balances.entry(*profit_account).or_default();
                *balance = add(*balance, profit)?;
            }
        }
        counted = year.start;
    }
    add_movements(&mut balances, entries, counted, from)?;
    Ok(balances)
}
