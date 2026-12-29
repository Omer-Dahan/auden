//! Repository for the journal of a book.

use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, parse_date};
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use crate::{BookDb, StoreError, project};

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

impl BookDb {
    /// Validates and stores an entry. Posting is idempotent per reference and number: a repeat
    /// of a stored entry is not stored again, and a different one under the same pair is refused.
    pub fn post_entry(&self, entry: &JournalEntry) -> Result<Posted, StoreError> {
        entry.validate()?;
        // Immediate, so that two processes cannot both find the pair free.
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        let posted = self.post_in(&tx, entry)?;
        tx.commit()?;
        Ok(posted)
    }

    /// [`Self::post_entry`] for a validated entry, inside a transaction of the caller.
    pub(crate) fn post_in(
        &self,
        conn: &Connection,
        entry: &JournalEntry,
    ) -> Result<Posted, StoreError> {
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

    /// Entries of both statuses dated within the period, both ends included, oldest first.
    pub fn list_entries(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<JournalEntry>, StoreError> {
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
                Ok(entry)
            })
            .collect()
    }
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
        conn.execute(
            "UPDATE journal_entry SET status = ?1 WHERE id = ?2",
            params![EntryStatus::Open.code(), id],
        )?;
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
            "INSERT INTO journal_line (entry_id, line_no, account, side, amount, project) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                line_no,
                line.account,
                line.side.code(),
                line.amount,
                line.project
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
        "SELECT account, side, amount, project FROM journal_line WHERE entry_id = ?1 ORDER BY line_no",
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
