//! Repository for bank reconciliation. The book lines of a bank account are the posted journal
//! lines of its ledger account. A single-entry business has the rows of its cash book instead,
//! which name no bank account and so may be matched in any of them.

use auden_core::bank_recon::{
    BookLine, BookLineId, ReconError, Reconciliation, StatementItem, check_match, sum,
};
use auden_core::deposit::DepositError;
use auden_core::journal::parse_date;
use auden_core::report::Period;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::receipt::conversion;
use crate::{BankAccount, BookDb, StoreError};

/// An active match, with who made it and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankMatch {
    pub id: i64,
    pub book_line: BookLineId,
    pub statement_row: i64,
    pub at: String,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchAuditRow {
    pub at: String,
    pub user: String,
    /// `match` or `unmatch`.
    pub action: String,
    pub match_id: i64,
    pub book_line: String,
    pub statement_row: i64,
}

impl BookDb {
    /// Matches a book line to a statement row of the same amount, dated at most `window` days
    /// apart, and returns the id of the match.
    pub fn match_bank_line(
        &self,
        account: BankAccount,
        book_line: BookLineId,
        statement_row: i64,
        window: u32,
        user: &str,
    ) -> Result<i64, StoreError> {
        let user = checked_user(user)?;
        let tx = self.write()?;
        let ledger = ledger_of(&tx, account)?;
        let line = self
            .book_lines(ledger, last_date())?
            .into_iter()
            .find(|line| line.id == book_line)
            .ok_or(ReconError::UnknownBookLine(book_line))?;
        let row = statement_items(&tx, account, last_date())?
            .into_iter()
            .find(|row| row.id == statement_row)
            .ok_or(ReconError::UnknownStatementLine(statement_row))?;
        let matches = self.bank_matches()?;
        if matches.iter().any(|found| found.book_line == book_line) {
            return Err(ReconError::BookLineMatched(book_line).into());
        }
        if matches.iter().any(|found| found.statement_row == row.id) {
            return Err(ReconError::StatementLineMatched(row.id).into());
        }
        check_match((line.date, line.amount), (row.date, row.amount), window)?;

        let (entry, line_no, cash) = match book_line {
            BookLineId::Journal { entry, line } => (Some(entry), Some(line), None),
            BookLineId::Cash(cash) => (None, None, Some(cash)),
        };
        let at = chrono::Local::now().to_rfc3339();
        tx.execute(
            "INSERT INTO bank_match (statement_row, entry_id, line_no, cash_row, matched_at, \
             matched_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![row.id, entry, line_no, cash, at, user],
        )?;
        let id = tx.last_insert_rowid();
        set_matched(&tx, row.id, true)?;
        audit(&tx, &at, user, "match", id, book_line, row.id)?;
        tx.commit()?;
        Ok(id)
    }

    /// Removes a match, leaving both of its lines unmatched and an audit row behind.
    pub fn unmatch_bank_line(&self, id: i64, user: &str) -> Result<(), StoreError> {
        let user = checked_user(user)?;
        let tx = self.write()?;
        let found = self
            .bank_matches()?
            .into_iter()
            .find(|found| found.id == id)
            .ok_or(ReconError::UnknownMatch(id))?;
        tx.execute("DELETE FROM bank_match WHERE id = ?1", [id])?;
        set_matched(&tx, found.statement_row, false)?;
        let at = chrono::Local::now().to_rfc3339();
        audit(
            &tx,
            &at,
            user,
            "unmatch",
            id,
            found.book_line,
            found.statement_row,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The active matches of all bank accounts, oldest first.
    pub fn bank_matches(&self) -> Result<Vec<BankMatch>, StoreError> {
        query(
            self.connection(),
            "SELECT id, entry_id, line_no, cash_row, statement_row, matched_at, matched_by \
             FROM bank_match ORDER BY id",
            [],
            |row| {
                let book_line = match row.get::<_, Option<i64>>(3)? {
                    Some(cash) => BookLineId::Cash(cash),
                    None => BookLineId::Journal {
                        entry: row.get(1)?,
                        line: row.get(2)?,
                    },
                };
                Ok(BankMatch {
                    id: row.get(0)?,
                    book_line,
                    statement_row: row.get(4)?,
                    at: row.get(5)?,
                    user: row.get(6)?,
                })
            },
        )
    }

    pub fn bank_match_audit_log(&self) -> Result<Vec<MatchAuditRow>, StoreError> {
        query(
            self.connection(),
            "SELECT at, user, action, match_id, book_line, statement_row \
             FROM bank_match_audit ORDER BY id",
            [],
            |row| {
                Ok(MatchAuditRow {
                    at: row.get(0)?,
                    user: row.get(1)?,
                    action: row.get(2)?,
                    match_id: row.get(3)?,
                    book_line: row.get(4)?,
                    statement_row: row.get(5)?,
                })
            },
        )
    }

    /// Both balances as of `to` and the lines of each side that had no counterpart by then. A
    /// match whose other side is dated after `to` leaves this side unmatched.
    pub fn bank_reconciliation(
        &self,
        account: BankAccount,
        to: NaiveDate,
    ) -> Result<Reconciliation, StoreError> {
        // One snapshot, so that the balances and the lists agree.
        let tx = self.connection().unchecked_transaction()?;
        let ledger = ledger_of(&tx, account)?;
        let book = self.book_lines(ledger, to)?;
        let statement = statement_items(&tx, account, to)?;
        let book_balance = if self.single_entry() {
            sum(book.iter().map(|line| line.amount))?
        } else {
            self.ledger(ledger, Period::new(to, to)?)?.closing
        };
        let statement_balance = sum(statement.iter().map(|row| row.amount))?;

        // A cash row matched in another account is still settled.
        let everywhere = self.bank_matches()?;
        let settled_rows: Vec<_> = everywhere
            .iter()
            .filter(|found| book.iter().any(|line| line.id == found.book_line))
            .map(|found| found.statement_row)
            .collect();
        let dated_by_then: Vec<i64> = query(
            &tx,
            "SELECT id FROM bank_statement_row WHERE value_date <= ?1",
            [to.to_string()],
            |row| row.get(0),
        )?;
        let unmatched_book = book
            .iter()
            .filter(|line| {
                !everywhere.iter().any(|found| {
                    found.book_line == line.id && dated_by_then.contains(&found.statement_row)
                })
            })
            .cloned()
            .collect();
        let unmatched_statement = statement
            .into_iter()
            .filter(|row| !settled_rows.contains(&row.id))
            .collect();
        Ok(Reconciliation {
            to,
            book_balance,
            statement_balance,
            unmatched_book,
            unmatched_statement,
        })
    }

    /// The book lines of the ledger account dated up to `to`, oldest first.
    fn book_lines(&self, ledger: u32, to: NaiveDate) -> Result<Vec<BookLine>, StoreError> {
        let line = |id, row: &rusqlite::Row<'_>| {
            Ok(BookLine {
                id,
                date: parse_date(&row.get::<_, String>(0)?).map_err(|err| conversion(0, err))?,
                amount: row.get(1)?,
                reference: row.get(2)?,
                description: row.get(3)?,
            })
        };
        if self.single_entry() {
            return query(
                self.connection(),
                "SELECT date, CASE kind WHEN 'income' THEN amount ELSE -amount END, reference, \
                 description, id FROM cash_row WHERE date <= ?1 ORDER BY date, id",
                [to.to_string()],
                |row| line(BookLineId::Cash(row.get(4)?), row),
            );
        }
        query(
            self.connection(),
            "SELECT e.date, CASE l.side WHEN 'debit' THEN l.amount ELSE -l.amount END, \
             e.reference || ' ' || e.number, e.description, e.id, l.line_no \
             FROM journal_line l JOIN journal_entry e ON e.id = l.entry_id \
             WHERE l.account = ?1 AND e.status = 'open' AND e.date <= ?2 \
             ORDER BY e.date, e.id, l.line_no",
            params![ledger, to.to_string()],
            |row| {
                let id = BookLineId::Journal {
                    entry: row.get(4)?,
                    line: row.get(5)?,
                };
                line(id, row)
            },
        )
    }
}

/// Later than any stored date. Dates are compared as text, where `NaiveDate::MAX` sorts first.
fn last_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default()
}

fn query<T>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, StoreError> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map(params, read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn checked_user(user: &str) -> Result<&str, StoreError> {
    let user = user.trim();
    if user.is_empty() {
        return Err(ReconError::EmptyUser.into());
    }
    Ok(user)
}

fn ledger_of(conn: &Connection, account: BankAccount) -> Result<u32, StoreError> {
    conn.query_row(
        "SELECT account FROM bank_account WHERE bank = ?1 AND branch = ?2 AND number = ?3",
        params![account.bank, account.branch, account.number],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| DepositError::UnknownBankAccount.into())
}

fn statement_items(
    conn: &Connection,
    account: BankAccount,
    to: NaiveDate,
) -> Result<Vec<StatementItem>, StoreError> {
    query(
        conn,
        "SELECT id, value_date, credit - debit, reference, description FROM bank_statement_row \
         WHERE bank = ?1 AND branch = ?2 AND number = ?3 AND value_date <= ?4 \
         ORDER BY value_date, id",
        params![account.bank, account.branch, account.number, to.to_string()],
        |row| {
            Ok(StatementItem {
                id: row.get(0)?,
                date: parse_date(&row.get::<_, String>(1)?).map_err(|err| conversion(1, err))?,
                amount: row.get(2)?,
                reference: row.get(3)?,
                description: row.get(4)?,
            })
        },
    )
}

fn set_matched(conn: &Connection, statement_row: i64, matched: bool) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE bank_statement_row SET matched = ?2 WHERE id = ?1",
        params![statement_row, matched],
    )?;
    Ok(())
}

fn audit(
    conn: &Connection,
    at: &str,
    user: &str,
    action: &str,
    match_id: i64,
    book_line: BookLineId,
    statement_row: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO bank_match_audit (at, user, action, match_id, book_line, statement_row, os_user, channel) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![
            at,
            user,
            action,
            match_id,
            book_line.to_string(),
            statement_row
        ],
    )?;
    Ok(())
}
