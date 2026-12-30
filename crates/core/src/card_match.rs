//! Card matching (התאמת כרטסת): a group of lines of one account that settle each other, and
//! the state of the card as of a date. Amounts are positive agorot, the direction is the side.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::NaiveDate;

use crate::account::Side;
use crate::journal::EntryStatus;
use crate::money::format_agorot;

/// How far apart the dates of an automatic match may be, unless another window is chosen.
pub const DEFAULT_WINDOW_DAYS: u32 = 60;

/// A journal line, by its entry and line as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineId {
    pub entry: i64,
    pub line: i64,
}

impl fmt::Display for LineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "j{}.{}", self.entry, self.line)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardLine {
    pub id: LineId,
    pub account: u32,
    pub date: NaiveDate,
    /// The status of the entry the line belongs to.
    pub status: EntryStatus,
    pub side: Side,
    pub amount: i64,
    /// ISO 4217 code of a foreign currency line, absent for shekels.
    pub currency: Option<String>,
}

/// Lines already marked as matched with each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchGroup {
    pub id: i64,
    pub lines: Vec<LineId>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CardMatchError {
    #[error("להתאמה נדרשות לפחות שתי שורות")]
    TooFewLines,
    #[error("השורה {0} נבחרה יותר מפעם אחת")]
    RepeatedLine(LineId),
    #[error("השורה {0} כבר שייכת להתאמה")]
    AlreadyMatched(LineId),
    #[error("כל השורות בהתאמה חייבות להיות מאותו חשבון")]
    DifferentAccounts,
    #[error("השורה {0} שייכת לפקודה בטיוטה, ואפשר להתאים רק פקודות פתוחות")]
    NotOpen(LineId),
    #[error("השורה {0} במטבע חוץ, ואפשר להתאים רק שורות בשקלים")]
    ForeignCurrency(LineId),
    #[error("בהתאמה נדרשות גם שורות חובה וגם שורות זכות")]
    OneSided,
    #[error(
        "סכום החובה {} שונה מסכום הזכות {}",
        format_agorot(*debit),
        format_agorot(*credit)
    )]
    Unbalanced { debit: i64, credit: i64 },
    #[error("הסיכום גדול מדי")]
    Overflow,
}

/// Whether `lines` may be marked as matched. `matched` holds the lines of the existing groups.
pub fn check_group(lines: &[CardLine], matched: &BTreeSet<LineId>) -> Result<(), CardMatchError> {
    let Some(first) = lines.first().filter(|_| lines.len() > 1) else {
        return Err(CardMatchError::TooFewLines);
    };
    let mut seen = BTreeSet::new();
    for line in lines {
        if !seen.insert(line.id) {
            return Err(CardMatchError::RepeatedLine(line.id));
        }
        if matched.contains(&line.id) {
            return Err(CardMatchError::AlreadyMatched(line.id));
        }
        if line.account != first.account {
            return Err(CardMatchError::DifferentAccounts);
        }
        if line.status != EntryStatus::Open {
            return Err(CardMatchError::NotOpen(line.id));
        }
        if line.currency.is_some() {
            return Err(CardMatchError::ForeignCurrency(line.id));
        }
    }
    if lines.iter().all(|line| line.side == first.side) {
        return Err(CardMatchError::OneSided);
    }
    let debit = side_sum(lines, Side::Debit)?;
    let credit = side_sum(lines, Side::Credit)?;
    if debit != credit {
        return Err(CardMatchError::Unbalanced { debit, credit });
    }
    Ok(())
}

fn side_sum<'a>(
    lines: impl IntoIterator<Item = &'a CardLine>,
    side: Side,
) -> Result<i64, CardMatchError> {
    lines
        .into_iter()
        .filter(|line| line.side == side)
        .try_fold(0_i64, |sum, line| sum.checked_add(line.amount))
        .ok_or(CardMatchError::Overflow)
}

/// Pairs of open shekel lines of one account, on opposite sides, of equal amounts and dated at
/// most `window` days apart, as debit and credit. `customers` names the customer of the lines
/// that have one, and lines of two different customers are never paired. A pair is proposed only
/// when neither line has another candidate, so what stays open never becomes unambiguous by
/// applying the proposals.
pub fn propose_pairs(
    lines: &[CardLine],
    matched: &BTreeSet<LineId>,
    customers: &BTreeMap<LineId, i64>,
    window: u32,
) -> Vec<[LineId; 2]> {
    let open: Vec<&CardLine> = lines
        .iter()
        .filter(|l| l.status == EntryStatus::Open && l.currency.is_none())
        .filter(|l| !matched.contains(&l.id))
        .collect();
    let fits = |a: &CardLine, b: &CardLine| {
        let same_customer = match (customers.get(&a.id), customers.get(&b.id)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        a.account == b.account
            && a.side != b.side
            && a.amount == b.amount
            && (a.date - b.date).num_days().unsigned_abs() <= u64::from(window)
            && same_customer
    };
    let only_candidate = |line: &CardLine| {
        let mut candidates = open.iter().filter(|other| fits(line, other));
        candidates.next().filter(|_| candidates.next().is_none())
    };
    open.iter()
        .filter(|line| line.side == Side::Debit)
        .filter_map(|debit| {
            let credit = only_candidate(debit)?;
            only_candidate(credit).map(|_| [debit.id, credit.id])
        })
        .collect()
}

/// The state of one card as of a date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardState {
    pub to: NaiveDate,
    pub debit: i64,
    pub credit: i64,
    /// Ids of the groups that are complete by `to`.
    pub groups: Vec<i64>,
    /// Lines that no complete group holds, in the order given.
    pub unmatched: Vec<CardLine>,
}

impl CardState {
    /// Debit less credit.
    pub fn balance(&self) -> i64 {
        // Both sums are non-negative, so the difference cannot overflow.
        self.debit - self.credit
    }
}

/// The open lines of `account` dated up to `to`. A group counts only when all of its lines
/// are among them, so a line paid after `to` is still unmatched on that date.
pub fn card_state(
    account: u32,
    lines: &[CardLine],
    groups: &[MatchGroup],
    to: NaiveDate,
) -> Result<CardState, CardMatchError> {
    let card: Vec<&CardLine> = lines
        .iter()
        .filter(|l| l.account == account && l.status == EntryStatus::Open && l.date <= to)
        .collect();
    let present: BTreeSet<LineId> = card.iter().map(|line| line.id).collect();
    let complete: Vec<&MatchGroup> = groups
        .iter()
        .filter(|g| !g.lines.is_empty() && g.lines.iter().all(|id| present.contains(id)))
        .collect();
    let matched: BTreeSet<LineId> = complete.iter().flat_map(|g| &g.lines).copied().collect();
    Ok(CardState {
        to,
        debit: side_sum(card.iter().copied(), Side::Debit)?,
        credit: side_sum(card.iter().copied(), Side::Credit)?,
        groups: complete.iter().map(|group| group.id).collect(),
        unmatched: card
            .into_iter()
            .filter(|line| !matched.contains(&line.id))
            .cloned()
            .collect(),
    })
}
