//! Repository for credit notes. An issued document is never changed or deleted: a credit note
//! reverses it in the journal, and one that is credited in full counts as cancelled.

use std::collections::BTreeSet;

use auden_core::account::Side;
use auden_core::credit_note::{CreditError, LABEL, Remaining};
use auden_core::document::IncomeKey;
use auden_core::journal::{EntryStatus, JournalEntry};
use auden_core::money::format_agorot;
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::document::{self, Document};
use crate::{AdminError, BookDb, StoreError, journal};

/// The key of the credit note counter in `document_counter`.
const COUNTER: &str = "credit";

/// What part of the original to credit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditScope<'a> {
    /// Agorot including VAT.
    Amount(i64),
    /// Whole lines of the original, by their position starting at 1.
    Lines(&'a [u32]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNote {
    pub number: u32,
    pub date: NaiveDate,
    /// Including VAT.
    pub amount: i64,
    pub vat: i64,
}

impl BookDb {
    /// Issues a credit note against an issued document under the next credit note number.
    /// Any failure stores nothing and takes no number.
    pub fn add_credit_note(
        &self,
        original: &Document,
        date: NaiveDate,
        scope: CreditScope<'_>,
    ) -> Result<CreditNote, StoreError> {
        let tx = self.write()?;
        // Read again inside the transaction, so that the remainder cannot change under us.
        let original = document::read_document(&tx, original.id)?;
        if original.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        let kind = original.content.kind;
        let number = match original.number {
            Some(number) if original.posted => number,
            _ if kind.posts_to_journal() => return Err(CreditError::NotPosted.into()),
            _ => return Err(CreditError::NotCreditable(kind.label()).into()),
        };
        if date < original.content.date {
            return Err(CreditError::BeforeOriginal.into());
        }
        let (remaining, posted_vat) = remaining(&tx, &original, number)?;
        let (lines, credited_lines) = match scope {
            CreditScope::Amount(amount) => (remaining.credit_amount(amount)?, BTreeSet::new()),
            CreditScope::Lines(wanted) => {
                let wanted: BTreeSet<u32> = wanted.iter().copied().collect();
                let parts = line_parts(&tx, &original, &wanted, &remaining.income)?;
                let lines = remaining.credit_lines(&parts, original.totals.subtotal, posted_vat)?;
                (lines, wanted)
            }
        };
        let credit: u32 = tx.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            [COUNTER],
            |row| row.get(0),
        )?;
        let sum = |account: Option<u32>, side| -> i64 {
            lines
                .iter()
                .filter(|line| line.side == side && account.is_none_or(|a| a == line.account))
                .map(|line| line.amount)
                .sum()
        };
        let note = CreditNote {
            number: credit,
            date,
            amount: sum(None, Side::Credit),
            vat: remaining
                .vat_account
                .map_or(0, |account| sum(Some(account), Side::Debit)),
        };
        let entry = JournalEntry {
            date,
            reference: LABEL.to_owned(),
            number: credit,
            description: format!("{LABEL} {credit} עבור {} {number}", kind.label()),
            status: EntryStatus::Open,
            lines,
        };
        entry.validate()?;
        document::require_free(&tx, &entry)?;
        journal::insert(&tx, &entry)?;
        tx.execute(
            "INSERT INTO credit_note (number, document_id, date, amount, vat) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![credit, original.id, date.to_string(), note.amount, note.vat],
        )?;
        for line_no in credited_lines {
            tx.execute(
                "INSERT INTO credit_note_line (credit_number, line_no) VALUES (?1, ?2)",
                params![credit, line_no],
            )?;
        }
        let subject = format!(
            "{credit} {} {number} {date} {}",
            kind.code(),
            format_agorot(note.amount),
        );
        self.audit(&tx, "credit-note", &subject)?;
        tx.commit()?;
        Ok(note)
    }
}

/// The journal entry of the original less the entries of its credit notes, and the VAT the
/// original posted. An entry of a document holds the receivable first, then the income
/// accounts and, when there is VAT, the VAT account last.
fn remaining(
    conn: &Connection,
    original: &Document,
    number: u32,
) -> Result<(Remaining, i64), StoreError> {
    let mut posted = journal::entry_lines(conn, original.content.kind.label(), number)?;
    if posted.is_empty() {
        return Err(CreditError::NotCreditable(original.content.kind.label()).into());
    }
    let receivable = posted.remove(0).account;
    let vat_line = if original.totals.vat > 0 {
        posted.pop()
    } else {
        None
    };
    let mut remaining = Remaining {
        receivable,
        income: posted
            .iter()
            .map(|line| ((line.account, line.project), line.amount))
            .collect(),
        vat_account: vat_line.as_ref().map(|line| line.account),
        vat: vat_line.map_or(0, |line| line.amount),
    };
    let posted_vat = remaining.vat;
    let mut statement =
        conn.prepare("SELECT number, vat FROM credit_note WHERE document_id = ?1")?;
    let notes = statement
        .query_map([original.id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(u32, i64)>, _>>()?;
    for (credit, vat) in notes {
        remaining.vat -= vat;
        let mut lines = journal::entry_lines(conn, LABEL, credit)?;
        // The customer's line is the only one on the credit side.
        lines.retain(|line| line.side == Side::Debit);
        if vat > 0 {
            lines.pop();
        }
        for line in lines {
            if let Some(income) = remaining
                .income
                .iter_mut()
                .find(|i| i.0 == (line.account, line.project))
            {
                income.1 -= line.amount;
            }
        }
    }
    Ok((remaining, posted_vat))
}

/// Income account and net amount of each of the wanted lines.
fn line_parts(
    conn: &Connection,
    original: &Document,
    wanted: &BTreeSet<u32>,
    posted: &[(IncomeKey, i64)],
) -> Result<Vec<(IncomeKey, i64)>, StoreError> {
    let settings = document::read_settings(conn)?;
    wanted
        .iter()
        .map(|&line_no| {
            let line = usize::try_from(line_no)
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|index| original.content.lines.get(index))
                .ok_or(CreditError::UnknownLine(line_no))?;
            let credited: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM credit_note_line l JOIN credit_note c \
                 ON c.number = l.credit_number WHERE c.document_id = ?1 AND l.line_no = ?2)",
                params![original.id, line_no],
                |row| row.get(0),
            )?;
            if credited {
                return Err(CreditError::LineCredited(line_no).into());
            }
            let mut account = document::income_account(conn, line, &settings)?;
            // A document issued without VAT may have been moved off a taxed account.
            if original.vat_rate == 0 && !posted.iter().any(|&((code, _), _)| code == account) {
                account = document::zero_vat_account(conn, account)?;
            }
            Ok(((account, line.project), line.total()?))
        })
        .collect()
}
