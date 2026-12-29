//! Figures of the management reports: tax advances, interest, reference gaps and the
//! "מערכת 1000" response file.

use chrono::NaiveDate;

use crate::customer::{TaxId, WithholdingRate};
use crate::journal::{JournalError, parse_date};
use crate::money::parse_agorot;
use crate::report::{Ledger, Period};

/// A rate in basis points of an amount, rounded half up. Nothing is due on a loss.
pub fn advance(turnover: i64, rate: u32) -> Result<i64, JournalError> {
    let due = (i128::from(turnover.max(0)) * i128::from(rate) + 5_000) / 10_000;
    i64::try_from(due).map_err(|_| JournalError::Overflow)
}

/// A balance that stood unchanged for a number of days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterestSpan {
    pub from: NaiveDate,
    pub days: i64,
    pub balance: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interest {
    pub spans: Vec<InterestSpan>,
    /// Interest on debit balances.
    pub debit: i64,
    /// Interest on credit balances.
    pub credit: i64,
}

/// Simple interest on the end of day balances of a ledger, over a 365 day year. Rates are
/// yearly, in basis points. Rounded half up once per side, over the whole period.
pub fn interest(
    ledger: &Ledger,
    period: Period,
    debit_rate: u32,
    credit_rate: u32,
) -> Result<Interest, JournalError> {
    let after = period.to().succ_opt().ok_or(JournalError::Overflow)?;
    let mut changes = vec![(period.from(), ledger.opening)];
    for line in &ledger.lines {
        match changes.last_mut() {
            Some(last) if last.0 == line.date => last.1 = line.balance,
            _ => changes.push((line.date, line.balance)),
        }
    }
    let ends = changes.iter().skip(1).map(|change| change.0).chain([after]);
    let spans: Vec<InterestSpan> = changes
        .iter()
        .zip(ends)
        .map(|(&(from, balance), end)| InterestSpan {
            from,
            days: (end - from).num_days(),
            balance,
        })
        .collect();

    let on = |sign: i64, rate: u32| {
        let product: i128 = spans
            .iter()
            .filter(|span| span.balance.signum() == sign)
            .map(|span| i128::from(span.balance.unsigned_abs()) * i128::from(span.days))
            .sum();
        const YEAR: i128 = 365 * 10_000;
        i64::try_from((product * i128::from(rate) + YEAR / 2) / YEAR)
            .map_err(|_| JournalError::Overflow)
    };
    Ok(Interest {
        debit: on(1, debit_rate)?,
        credit: on(-1, credit_rate)?,
        spans,
    })
}

/// The runs of numbers missing between the first and the last of `within`, both ends of each
/// run included. A number found in `taken` is not missing.
pub fn missing_numbers(within: &[u32], taken: &[u32]) -> Vec<(u32, u32)> {
    let (Some(&first), Some(&last)) = (within.iter().min(), within.iter().max()) else {
        return Vec::new();
    };
    let mut used: Vec<u32> = taken
        .iter()
        .chain(within)
        .copied()
        .filter(|number| (first..=last).contains(number))
        .collect();
    used.sort_unstable();
    used.windows(2)
        .filter(|pair| pair[1] - pair[0] > 1)
        .map(|pair| (pair[0] + 1, pair[1] - 1))
        .collect()
}

/// One supplier of a "מערכת 1000" response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxAnswer {
    pub tax_id: TaxId,
    pub withholding: WithholdingRate,
    pub valid_until: NaiveDate,
}

/// Reads a response of lines `tax id,withholding percent,valid until`. Blank lines are skipped.
/// The second list holds the numbers of the lines that could not be read.
pub fn parse_tax_response(text: &str) -> (Vec<TaxAnswer>, Vec<usize>) {
    let mut answers = Vec::new();
    let mut invalid = Vec::new();
    for (number, line) in (1..).zip(text.trim_start_matches('\u{feff}').lines()) {
        if line.trim().is_empty() {
            continue;
        }
        match parse_answer(line) {
            Some(answer) => answers.push(answer),
            None => invalid.push(number),
        }
    }
    (answers, invalid)
}

fn parse_answer(line: &str) -> Option<TaxAnswer> {
    let mut fields = line.split(',').map(str::trim);
    let tax_id = fields.next()?.parse().ok()?;
    // A percentage with two decimals reads like an amount of shekels and agorot.
    let rate = u16::try_from(parse_agorot(fields.next()?).ok()?).ok()?;
    let valid_until = parse_date(fields.next()?).ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some(TaxAnswer {
        tax_id,
        withholding: WithholdingRate::from_hundredths(rate).ok()?,
        valid_until,
    })
}
