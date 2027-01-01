//! Repository for the journal of a book.

use std::collections::BTreeSet;

use auden_core::document::DocumentKind;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, parse_date};
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use crate::{
    BookDb, EditError, EntryEdit, Signature, StoreError, cheque, doc_admin, edit, project, receipt,
};

pub(crate) const SELECT: &str =
    "SELECT id, date, reference, number, description, status FROM journal_entry";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostOutcome {
    Created,
    /// The same entry was already posted, nothing changed.
    Unchanged,
    /// A stored draft was posted again as open.
    Opened,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Posted {
    pub id: i64,
    pub outcome: PostOutcome,
}

/// The entries a correction wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corrected {
    pub storno: i64,
    pub correction: i64,
}

/// Where an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Manual,
    Document,
    Receipt,
    /// Money moving at the bank: a deposit or a supplier payment.
    Bank,
}

impl SourceKind {
    pub const ALL: [Self; 4] = [Self::Manual, Self::Document, Self::Receipt, Self::Bank];

    /// Stable code used on the command line.
    pub fn code(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Document => "document",
            Self::Receipt => "receipt",
            Self::Bank => "bank",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "ידני",
            Self::Document => "מסמך",
            Self::Receipt => "קבלה",
            Self::Bank => "בנק",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySource {
    pub kind: SourceKind,
    /// Names the source record, absent for a manual entry.
    pub name: Option<String>,
}

/// Why an entry, or a part of it, cannot be changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLock {
    /// A source record owns the entry, nothing in it can change.
    Source(String),
    /// A pad invoice that was cancelled or credited, by its number.
    Reversed(u32),
    /// Matched to a bank statement line of this date: the date and lines cannot change.
    BankMatched(String),
    /// The date is in a closed tax year.
    ClosedYear,
    /// The date is in a closed month, `YYYY-MM`.
    ClosedMonth(String),
}

impl EntryLock {
    /// The message the refused edit gets.
    pub fn message(&self) -> String {
        StoreError::from(self.clone()).to_string()
    }
}

impl From<EntryLock> for StoreError {
    fn from(lock: EntryLock) -> Self {
        match lock {
            EntryLock::Source(name) => EditError::GeneratedEntry(name).into(),
            EntryLock::Reversed(number) => EditError::ReversedInvoice(number).into(),
            EntryLock::BankMatched(date) => EditError::BankMatched(date).into(),
            EntryLock::ClosedYear => Self::ClosedPeriod,
            EntryLock::ClosedMonth(month) => Self::ClosedMonth(month),
        }
    }
}

/// What to narrow the journal by. An absent part does not narrow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalFilter {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Entries with a line of this account.
    pub account: Option<u32>,
    /// Part of the reference or of the description.
    pub text: Option<String>,
    /// In agorot: the amount of one line, or the total of the entry.
    pub amount: Option<i64>,
    pub source: Option<SourceKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundEntry {
    pub id: i64,
    pub entry: JournalEntry,
    pub source: EntrySource,
}

/// The part an entry plays in a reversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reversal {
    /// A storno cancelled it.
    Reversed,
    /// It is the storno of another entry.
    Storno,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryDetail {
    pub id: i64,
    pub entry: JournalEntry,
    pub source: EntrySource,
    pub locks: Vec<EntryLock>,
    pub reversal: Option<Reversal>,
}

impl BookDb {
    /// Validates and stores an entry. Posting is idempotent per reference and number: a repeat
    /// of a stored entry is not stored again, and a different one under the same pair is refused.
    /// A new entry may not take a reference of the documents the system numbers.
    pub fn post_entry(&self, entry: &JournalEntry) -> Result<Posted, StoreError> {
        entry.validate()?;
        self.post_checked(entry, edit::is_generated(entry.reference.trim()))
    }

    /// [`Self::post_entry`] without the refusal, for the entry of a stored source record.
    pub(crate) fn post_generated(&self, entry: &JournalEntry) -> Result<Posted, StoreError> {
        entry.validate()?;
        self.post_checked(entry, false)
    }

    fn post_checked(&self, entry: &JournalEntry, reserved: bool) -> Result<Posted, StoreError> {
        // Immediate, so that two processes cannot both find the pair free.
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        let posted = post_in(&tx, entry)?;
        if reserved && posted.outcome == PostOutcome::Created {
            // Dropping the transaction takes the entry back.
            return Err(StoreError::ReservedReference(
                entry.reference.trim().to_owned(),
            ));
        }
        if posted.outcome != PostOutcome::Unchanged {
            self.audit(&tx, "journal-post", &subject(entry))?;
        }
        tx.commit()?;
        Ok(posted)
    }

    /// Posts drafts in one transaction: when any of them is refused, none is posted. An id
    /// given twice counts once. Returns the number of entries posted.
    pub fn post_drafts(&self, ids: &[i64]) -> Result<usize, StoreError> {
        let ids: BTreeSet<i64> = ids.iter().copied().collect();
        if ids.is_empty() {
            return Ok(0);
        }
        let tx = self.write()?;
        let mut subjects = Vec::new();
        for &id in &ids {
            let mut entry = read_draft(&tx, id)?;
            entry.status = EntryStatus::Open;
            entry.validate()?;
            set_status(&tx, id, entry.status)?;
            subjects.push(subject(&entry));
        }
        self.audit(&tx, "journal-release", &subjects.join("; "))?;
        tx.commit()?;
        Ok(ids.len())
    }

    /// Deletes a draft that no source record owns. A posted entry is never deleted.
    pub fn delete_entry_draft(&self, id: i64, reason: &str) -> Result<(), StoreError> {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(EditError::EmptyReason.into());
        }
        let tx = self.write()?;
        let entry = read_draft(&tx, id)?;
        require_unowned(&tx, id, &entry)?;
        require_unmatched(&tx, id)?;
        tx.execute("DELETE FROM journal_line WHERE entry_id = ?1", [id])?;
        tx.execute("DELETE FROM journal_entry WHERE id = ?1", [id])?;
        let subject = format!("{}, {reason}", subject(&entry));
        self.audit(&tx, "journal-delete", &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// Cancels a final entry posted by hand with a storno dated `date`, under the same
    /// reference. Returns the id of the storno.
    pub fn reverse(&self, id: i64, date: NaiveDate, by: Signature<'_>) -> Result<i64, StoreError> {
        edit::require_signed(by)?;
        let tx = self.write()?;
        let (entry, storno) = storno_in(&tx, id, date, by)?;
        link(&tx, id, storno, None, by)?;
        let subject = format!("{}, {}", subject(&entry), by.reason.trim());
        self.audit(&tx, "journal-reverse", &subject)?;
        tx.commit()?;
        Ok(storno)
    }

    /// [`Self::reverse`] and, in the same transaction, a new final entry: the old one with the
    /// parts of `edit` replaced. Without a new date it keeps the date of the old one.
    pub fn correct(
        &self,
        id: i64,
        storno_date: NaiveDate,
        edit: &EntryEdit,
        by: Signature<'_>,
    ) -> Result<Corrected, StoreError> {
        edit::require_signed(by)?;
        let tx = self.write()?;
        let (entry, storno) = storno_in(&tx, id, storno_date, by)?;
        let mut new = JournalEntry {
            date: edit.date.unwrap_or(entry.date),
            description: edit
                .description
                .as_deref()
                .map_or_else(|| entry.description.clone(), |text| text.trim().to_owned()),
            lines: edit.lines.clone().unwrap_or_else(|| entry.lines.clone()),
            ..entry.clone()
        };
        if new == entry {
            return Err(EditError::NothingToCorrect.into());
        }
        new.number = next_number(&tx, &entry.reference)?;
        new.validate()?;
        let correction = insert(&tx, &new)?;
        link(&tx, id, storno, Some(correction), by)?;
        let subject = format!("{}, {}", subject(&entry), by.reason.trim());
        self.audit(&tx, "journal-correct", &subject)?;
        tx.commit()?;
        Ok(Corrected { storno, correction })
    }

    /// Entries of both statuses dated within the period, both ends included, oldest first.
    pub fn list_entries(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<JournalEntry>, StoreError> {
        let numbered = self.list_numbered_entries(from, to)?;
        Ok(numbered.into_iter().map(|(_, entry)| entry).collect())
    }

    /// [`BookDb::list_entries`], each entry with its id.
    pub(crate) fn list_numbered_entries(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<(i64, JournalEntry)>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(&format!(
            "{SELECT} WHERE date BETWEEN ?1 AND ?2 ORDER BY date, id"
        ))?;
        let headers = statement
            .query_map([from.to_string(), to.to_string()], header_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        headers
            .into_iter()
            .map(|(id, mut entry)| {
                entry.lines = read_lines(self.connection(), id)?;
                Ok((id, entry))
            })
            .collect()
    }

    /// The entries of both statuses that pass the filter, oldest first.
    pub fn find_entries(&self, filter: &JournalFilter) -> Result<Vec<FoundEntry>, StoreError> {
        if let (Some(from), Some(to)) = (filter.from, filter.to)
            && from > to
        {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let text = filter.text.as_deref().map(str::trim);
        // One snapshot, so that headers, lines and sources agree.
        let tx = self.connection().unchecked_transaction()?;
        let mut statement = tx.prepare(&format!(
            "{SELECT} AS e WHERE (?1 IS NULL OR date >= ?1) AND (?2 IS NULL OR date <= ?2) \
             AND (?3 IS NULL OR EXISTS (SELECT 1 FROM journal_line \
                 WHERE entry_id = e.id AND account = ?3)) \
             AND (?4 IS NULL OR instr(lower(reference), lower(?4)) > 0 \
                 OR instr(lower(description), lower(?4)) > 0) \
             AND (?5 IS NULL OR EXISTS (SELECT 1 FROM journal_line \
                 WHERE entry_id = e.id AND amount = ?5) \
                 OR (SELECT SUM(amount) FROM journal_line \
                 WHERE entry_id = e.id AND side = 'debit') = ?5) \
             ORDER BY date, id"
        ))?;
        let headers = statement
            .query_map(
                params![
                    filter.from.map(|date| date.to_string()),
                    filter.to.map(|date| date.to_string()),
                    filter.account,
                    text,
                    filter.amount,
                ],
                header_from_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut found = Vec::new();
        for (id, mut entry) in headers {
            let source = read_source(&tx, id, &entry)?;
            if filter.source.is_some_and(|kind| kind != source.kind) {
                continue;
            }
            entry.lines = read_lines(&tx, id)?;
            found.push(FoundEntry { id, entry, source });
        }
        Ok(found)
    }

    /// One entry with its lines, its source and everything that locks it.
    pub fn entry_detail(&self, id: i64) -> Result<EntryDetail, StoreError> {
        let tx = self.connection().unchecked_transaction()?;
        let (_, mut entry) = tx
            .query_row(&format!("{SELECT} WHERE id = ?1"), [id], header_from_row)
            .optional()?
            .ok_or(EditError::EntryIdNotFound(id))?;
        entry.lines = read_lines(&tx, id)?;
        let source = read_source(&tx, id, &entry)?;
        let mut locks: Vec<_> = source_lock(&tx, &entry, &source)?.into_iter().collect();
        locks.extend(matched_on(&tx, id)?.map(EntryLock::BankMatched));
        let closed: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM closed_period WHERE ?1 >= first_day AND ?1 < next_day)",
            [entry.date.to_string()],
            |row| row.get(0),
        )?;
        let month: Option<String> = tx
            .query_row(
                "SELECT month FROM closed_month WHERE month = substr(?1, 1, 7)",
                [entry.date.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        match month {
            Some(month) => locks.push(EntryLock::ClosedMonth(month)),
            None if closed => locks.push(EntryLock::ClosedYear),
            None => {}
        }
        let reversal = tx
            .query_row(
                "SELECT entry_id = ?1 FROM journal_reversal WHERE entry_id = ?1 OR storno_id = ?1",
                [id],
                |row| row.get::<_, bool>(0),
            )
            .optional()?
            .map(|original| {
                if original {
                    Reversal::Reversed
                } else {
                    Reversal::Storno
                }
            });
        Ok(EntryDetail {
            reversal,
            id,
            entry,
            source,
            locks,
        })
    }
}

/// How an audit row names an entry.
pub(crate) fn subject(entry: &JournalEntry) -> String {
    format!("{} {} {}", entry.reference.trim(), entry.number, entry.date)
}

/// The entry with its lines, refused unless it is a draft.
fn read_draft(conn: &Connection, id: i64) -> Result<JournalEntry, StoreError> {
    let (_, mut entry) = conn
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], header_from_row)
        .optional()?
        .ok_or(EditError::EntryIdNotFound(id))?;
    if entry.status != EntryStatus::Draft {
        return Err(EditError::NotDraft(id).into());
    }
    entry.lines = read_lines(conn, id)?;
    Ok(entry)
}

fn set_status(conn: &Connection, id: i64, status: EntryStatus) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE journal_entry SET status = ?1 WHERE id = ?2",
        params![status.code(), id],
    )?;
    Ok(())
}

/// The record links come first: an imported entry may carry any reference.
fn read_source(
    conn: &Connection,
    id: i64,
    entry: &JournalEntry,
) -> Result<EntrySource, StoreError> {
    let historical: Option<(String, u32)> = conn
        .query_row(
            "SELECT d.kind, d.number FROM historical_document h \
             JOIN document d ON d.id = h.document_id WHERE h.entry_id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((kind, number)) = historical {
        let kind: DocumentKind = kind.parse()?;
        return Ok(EntrySource {
            kind: SourceKind::Document,
            name: Some(format!("{} {number} (מסמך היסטורי שיובא)", kind.label())),
        });
    }
    let image: Option<String> = conn
        .query_row(
            "SELECT image FROM imported_document WHERE entry_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(image) = image {
        return Ok(EntrySource {
            kind: SourceKind::Document,
            name: Some(format!("מסמך סרוק {image}")),
        });
    }
    let reference = entry.reference.as_str();
    if !edit::is_generated(reference) {
        return Ok(EntrySource {
            kind: SourceKind::Manual,
            name: None,
        });
    }
    let original = reference.trim_start_matches("ביטול ");
    let kind = if original == receipt::REFERENCE {
        SourceKind::Receipt
    } else if original == cheque::PAYMENT || edit::is_deposit(original) {
        SourceKind::Bank
    } else {
        SourceKind::Document
    };
    Ok(EntrySource {
        kind,
        name: Some(format!("{reference} {}", entry.number)),
    })
}

/// The lock the source puts on the whole entry, if any.
fn source_lock(
    conn: &Connection,
    entry: &JournalEntry,
    source: &EntrySource,
) -> Result<Option<EntryLock>, StoreError> {
    let Some(name) = &source.name else {
        return Ok(None);
    };
    let pad = DocumentKind::PadInvoice;
    // A historical or scanned pad invoice is named differently and stays locked.
    if *name != format!("{} {}", pad.label(), entry.number) {
        return Ok(Some(EntryLock::Source(name.clone())));
    }
    let reversed: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM document d WHERE d.kind = ?1 AND d.number = ?2 \
         AND (EXISTS (SELECT 1 FROM document_cancellation WHERE document_id = d.id) \
         OR EXISTS (SELECT 1 FROM credit_note WHERE document_id = d.id)))",
        params![pad.code(), entry.number],
        |row| row.get(0),
    )?;
    Ok(reversed.then_some(EntryLock::Reversed(entry.number)))
}

/// The date of the first statement line matched to the entry.
fn matched_on(conn: &Connection, id: i64) -> Result<Option<String>, StoreError> {
    let date = conn.query_row(
        "SELECT MIN(r.value_date) FROM bank_linked m \
         JOIN bank_statement_row r ON r.id = m.statement_row WHERE m.entry_id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(date)
}

/// Stores a validated entry inside a transaction of the caller.
pub(crate) fn post_in(conn: &Connection, entry: &JournalEntry) -> Result<Posted, StoreError> {
    let entry = JournalEntry {
        reference: entry.reference.trim().to_owned(),
        description: entry.description.trim().to_owned(),
        ..entry.clone()
    };
    let stored = conn
        .query_row(
            &format!("{SELECT} WHERE reference = ?1 AND number = ?2"),
            params![entry.reference, entry.number],
            header_from_row,
        )
        .optional()?;
    Ok(match stored {
        Some((id, mut stored)) => {
            stored.lines = read_lines(conn, id)?;
            repost(conn, id, stored, entry)?
        }
        None => Posted {
            id: insert(conn, &entry)?,
            outcome: PostOutcome::Created,
        },
    })
}

/// Refuses an entry that a source record owns. A pad invoice is written by hand, so its entry
/// stays editable until the invoice is cancelled or credited.
pub(crate) fn require_unowned(
    conn: &Connection,
    id: i64,
    entry: &JournalEntry,
) -> Result<(), StoreError> {
    let source = read_source(conn, id, entry)?;
    match source_lock(conn, entry, &source)? {
        Some(lock) => Err(lock.into()),
        None => Ok(()),
    }
}

/// Refuses a new date or new lines in a final entry that no source record may change.
pub(crate) fn require_editable(
    conn: &Connection,
    id: i64,
    entry: &JournalEntry,
) -> Result<(), StoreError> {
    if entry.status == EntryStatus::Open && read_source(conn, id, entry)?.name.is_none() {
        return Err(EditError::FinalEntry(id).into());
    }
    Ok(())
}

/// Writes the storno of a final entry posted by hand. Returns the entry and the storno's id.
/// A bank match stays on the original.
fn storno_in(
    conn: &Connection,
    id: i64,
    date: NaiveDate,
    by: Signature<'_>,
) -> Result<(JournalEntry, i64), StoreError> {
    let (_, mut entry) = conn
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], header_from_row)
        .optional()?
        .ok_or(EditError::EntryIdNotFound(id))?;
    entry.lines = read_lines(conn, id)?;
    // An entry of a source, a pad invoice included, is cancelled at the source.
    if let Some(name) = read_source(conn, id, &entry)?.name {
        return Err(EditError::GeneratedEntry(name).into());
    }
    if entry.status == EntryStatus::Draft {
        return Err(EditError::DraftStorno(id).into());
    }
    let storno: Option<i64> = conn
        .query_row(
            "SELECT storno_id FROM journal_reversal WHERE entry_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(storno) = storno {
        return Err(EditError::AlreadyReversed(id, storno).into());
    }
    let is_storno: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM journal_reversal WHERE storno_id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if is_storno {
        return Err(EditError::StornoOfStorno(id).into());
    }
    let storno = JournalEntry {
        date,
        number: next_number(conn, &entry.reference)?,
        description: format!(
            "סטורנו {} {}: {}",
            entry.reference,
            entry.number,
            by.reason.trim()
        ),
        lines: doc_admin::reversed(entry.lines.clone()),
        ..entry.clone()
    };
    storno.validate()?;
    let storno = insert(conn, &storno)?;
    Ok((entry, storno))
}

impl BookDb {
    /// Reverses a final entry inside the caller's transaction, by a storno of `date`, or of the
    /// date of the entry.
    pub(crate) fn reverse_in(
        &self,
        conn: &Connection,
        id: i64,
        date: Option<NaiveDate>,
        by: Signature<'_>,
    ) -> Result<i64, StoreError> {
        let date = match date {
            Some(date) => date,
            None => {
                conn.query_row(&format!("{SELECT} WHERE id = ?1"), [id], header_from_row)?
                    .1
                    .date
            }
        };
        let (entry, storno) = storno_in(conn, id, date, by)?;
        link(conn, id, storno, None, by)?;
        let subject = format!("{}, {}", subject(&entry), by.reason.trim());
        self.audit(conn, "journal-reverse", &subject)?;
        Ok(storno)
    }
}

fn next_number(conn: &Connection, reference: &str) -> Result<u32, StoreError> {
    let number = conn.query_row(
        "SELECT MAX(number) + 1 FROM journal_entry WHERE reference = ?1",
        [reference],
        |row| row.get(0),
    )?;
    Ok(number)
}

/// Links a storno, and its correction, to the original, and logs who did it and why.
fn link(
    conn: &Connection,
    id: i64,
    storno: i64,
    correction: Option<i64>,
    by: Signature<'_>,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO journal_reversal (entry_id, storno_id, correction_id) VALUES (?1, ?2, ?3)",
        params![id, storno, correction],
    )?;
    let change = |field, new: i64| edit::Change {
        field,
        old: String::new(),
        new: new.to_string(),
    };
    let mut changes = vec![change("storno", storno)];
    changes.extend(correction.map(|correction| change("correction", correction)));
    edit::audit(conn, "journal", id, by, &changes)
}

/// Refuses an entry with a line matched to the bank statement.
pub(crate) fn require_unmatched(conn: &Connection, id: i64) -> Result<(), StoreError> {
    match matched_on(conn, id)? {
        Some(date) => Err(EditError::BankMatched(date).into()),
        None => Ok(()),
    }
}

/// [`BookDb::post_entry`] for a validated entry of an imported file, inside a transaction of
/// the caller. Entries the book already has are left alone, generated ones included.
pub(crate) fn import_entry(conn: &Connection, entry: &JournalEntry) -> Result<Posted, StoreError> {
    let posted = post_in(conn, entry)?;
    let reference = entry.reference.trim();
    if posted.outcome == PostOutcome::Created && edit::is_generated(reference) {
        // The caller's transaction is dropped on the error, taking the entry back.
        return Err(StoreError::ReservedReference(reference.to_owned()));
    }
    Ok(posted)
}

fn repost(
    conn: &Connection,
    id: i64,
    mut stored: JournalEntry,
    mut entry: JournalEntry,
) -> Result<Posted, StoreError> {
    let opens = stored.status == EntryStatus::Draft && entry.status == EntryStatus::Open;
    if opens {
        stored.status = EntryStatus::Open;
    } else if entry.status == EntryStatus::Draft {
        // A late repeat of the draft must not clash with the entry that was opened since.
        entry.status = stored.status;
    }
    // The order in which lines were typed does not make it a different entry.
    stored.lines.sort();
    entry.lines.sort();
    if stored != entry {
        return Err(StoreError::EntryConflict {
            reference: entry.reference,
            number: entry.number,
        });
    }
    if opens {
        set_status(conn, id, EntryStatus::Open)?;
    }
    Ok(Posted {
        id,
        outcome: if opens {
            PostOutcome::Opened
        } else {
            PostOutcome::Unchanged
        },
    })
}

pub(crate) fn insert(conn: &Connection, entry: &JournalEntry) -> Result<i64, StoreError> {
    conn.execute(
        "INSERT INTO journal_entry (date, reference, number, description, status) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            entry.date.to_string(),
            entry.reference,
            entry.number,
            entry.description,
            entry.status.code(),
        ],
    )?;
    let id = conn.last_insert_rowid();
    insert_lines(conn, id, &entry.lines)?;
    Ok(id)
}

pub(crate) fn insert_lines(
    conn: &Connection,
    id: i64,
    lines: &[JournalLine],
) -> Result<(), StoreError> {
    for (line_no, line) in (1_i64..).zip(lines) {
        require_account(conn, line.account)?;
        if let Some(code) = line.project {
            project::require(conn, code)?;
        }
        conn.execute(
            "INSERT INTO journal_line (entry_id, line_no, account, side, amount, project, \
             value_date, second_reference, sort_code) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                line_no,
                line.account,
                line.side.code(),
                line.amount,
                line.project,
                line.value_date.map(|date| date.to_string()),
                line.second_reference,
                line.sort_code,
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn require_account(conn: &Connection, code: u32) -> Result<(), StoreError> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM account WHERE code = ?1)",
        [code],
        |row| row.get(0),
    )?;
    if !known {
        return Err(StoreError::AccountNotFound(code));
    }
    Ok(())
}

/// The entry without its lines, which are read separately.
pub(crate) fn header_from_row(row: &Row<'_>) -> rusqlite::Result<(i64, JournalEntry)> {
    let entry = JournalEntry {
        date: parse_date(&row.get::<_, String>(1)?).map_err(|err| conversion(1, err))?,
        reference: row.get(2)?,
        number: row.get(3)?,
        description: row.get(4)?,
        status: row
            .get::<_, String>(5)?
            .parse()
            .map_err(|err| conversion(5, err))?,
        lines: Vec::new(),
    };
    Ok((row.get(0)?, entry))
}

/// The lines of the entry stored under the pair, in the order they were posted.
pub(crate) fn entry_lines(
    conn: &Connection,
    reference: &str,
    number: u32,
) -> Result<Vec<JournalLine>, StoreError> {
    let id = conn
        .query_row(
            "SELECT id FROM journal_entry WHERE reference = ?1 AND number = ?2",
            params![reference, number],
            |row| row.get(0),
        )
        .optional()?;
    id.map_or_else(|| Ok(Vec::new()), |id| read_lines(conn, id))
}

pub(crate) fn read_lines(conn: &Connection, entry_id: i64) -> Result<Vec<JournalLine>, StoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT account, side, amount, project, value_date, second_reference, sort_code \
         FROM journal_line WHERE entry_id = ?1 ORDER BY line_no",
    )?;
    let rows = statement.query_map([entry_id], |row| {
        Ok(JournalLine {
            account: row.get(0)?,
            side: row
                .get::<_, String>(1)?
                .parse()
                .map_err(|err| conversion(1, err))?,
            amount: row.get(2)?,
            project: row.get(3)?,
            value_date: row
                .get::<_, Option<String>>(4)?
                .map(|date| parse_date(&date))
                .transpose()
                .map_err(|err| conversion(4, err))?,
            second_reference: row.get(5)?,
            sort_code: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn conversion(
    column: usize,
    err: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err))
}
