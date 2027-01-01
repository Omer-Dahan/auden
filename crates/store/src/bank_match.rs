//! Group matches: one statement row against several book lines, or several rows against one
//! line. A bank that took a fee out of the amount gets a fee entry for the difference. Single
//! matches are in `bank_recon`.

use std::collections::{BTreeMap, BTreeSet};

use auden_core::account::Side;
use auden_core::bank_recon::{BookLineId, ReconError, check_match, sum};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::bank_recon::{
    BANK_REFERENCE, compared_date, due_dates, last_date, ledger_of, links, next_number, query,
    require_open_date, statement_items,
};
use crate::{BankAccount, BookDb, Signature, StoreError, edit, journal};

const FEE_DESCRIPTION: &str = "עמלת בנק";

/// A group match to save. One of the two sides holds exactly one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBankGroup {
    pub account: BankAccount,
    pub book_lines: Vec<BookLineId>,
    pub statement_rows: Vec<i64>,
    /// The account charged when the rows add up to less than the book lines.
    pub fee_account: Option<u32>,
    /// The most days between the single item and each item of the other side.
    pub window: u32,
}

/// A saved group match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankGroup {
    pub id: i64,
    pub account: BankAccount,
    /// The book lines chosen and, with a fee, the bank line of the fee entry.
    pub book_lines: Vec<BookLineId>,
    pub statement_rows: Vec<i64>,
    pub fee_entry: Option<i64>,
    pub reason: String,
    pub at: String,
    pub user: String,
}

impl BookDb {
    /// Saves a group match and, when there is a difference, its fee entry, both or neither.
    /// The amounts of the two sides must then be equal. No date may be in a closed month or
    /// year, and no line or row may be in another match.
    pub fn match_bank_group(
        &self,
        group: &NewBankGroup,
        by: Signature<'_>,
    ) -> Result<i64, StoreError> {
        edit::require_signed(by)?;
        let (user, reason) = (by.user.trim(), by.reason.trim());
        let NewBankGroup {
            account,
            ref book_lines,
            ref statement_rows,
            fee_account,
            window,
        } = *group;
        let chosen: BTreeSet<BookLineId> = book_lines.iter().copied().collect();
        let picked: BTreeSet<i64> = statement_rows.iter().copied().collect();
        let (lines, rows) = (book_lines.len(), statement_rows.len());
        if chosen.len() != lines
            || picked.len() != rows
            || lines.min(rows) != 1
            || (lines.max(rows) < 2 && fee_account.is_none())
        {
            return Err(ReconError::GroupShape.into());
        }
        if fee_account.is_some() && self.single_entry() {
            return Err(ReconError::SingleEntry.into());
        }

        let tx = self.write()?;
        let ledger = ledger_of(&tx, account)?;
        let book = self.book_lines(ledger, last_date())?;
        let statement = statement_items(&tx, account, last_date())?;
        let due = due_dates(&tx)?;
        let matched = links(&tx)?;

        let mut book_amounts = Vec::new();
        let mut dates = Vec::new();
        for &id in &chosen {
            let line = book
                .iter()
                .find(|line| line.id == id)
                .ok_or(ReconError::UnknownBookLine(id))?;
            if matched.iter().any(|link| link.book_line == id) {
                return Err(ReconError::BookLineMatched(id).into());
            }
            require_open_date(&tx, line.date)?;
            book_amounts.push(line.amount);
            dates.push(compared_date(&due, line));
        }
        let mut row_amounts = Vec::new();
        let mut row_dates = Vec::new();
        for &id in &picked {
            let row = statement
                .iter()
                .find(|row| row.id == id)
                .ok_or(ReconError::UnknownStatementLine(id))?;
            if matched.iter().any(|link| link.statement_row == id) {
                return Err(ReconError::StatementLineMatched(id).into());
            }
            require_open_date(&tx, row.date)?;
            row_amounts.push(row.amount);
            row_dates.push(row.date);
        }
        // Only the dates are compared here, the amounts are compared as sums.
        for &line in &dates {
            for &row in &row_dates {
                check_match((line, 0), (row, 0), window)?;
            }
        }

        let difference = sum(row_amounts)?
            .checked_sub(sum(book_amounts)?)
            .ok_or(ReconError::Overflow)?;
        let mut members: Vec<BookLineId> = chosen.into_iter().collect();
        let fee_entry = match fee_account {
            None if difference != 0 => return Err(ReconError::AmountMismatch.into()),
            None => None,
            Some(_) if difference >= 0 => return Err(ReconError::NoFee.into()),
            Some(fee_account) => {
                if fee_account == ledger {
                    return Err(ReconError::BankLineCount.into());
                }
                let date = row_dates.iter().max().copied().unwrap_or_else(last_date);
                let entry = self.post_fee(&tx, ledger, fee_account, date, difference)?;
                members.push(BookLineId::Journal { entry, line: 1 });
                Some(entry)
            }
        };

        let at = chrono::Local::now().to_rfc3339();
        tx.execute(
            "INSERT INTO bank_group (bank, branch, number, fee_entry, reason, matched_at, \
             matched_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                account.bank,
                account.branch,
                account.number,
                fee_entry,
                reason,
                at,
                user
            ],
        )?;
        let id = tx.last_insert_rowid();
        for &line in &members {
            let (entry, line_no, cash) = match line {
                BookLineId::Journal { entry, line } => (Some(entry), Some(line), None),
                BookLineId::Cash(cash) => (None, None, Some(cash)),
            };
            tx.execute(
                "INSERT INTO bank_group_line (group_id, entry_id, line_no, cash_row) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, entry, line_no, cash],
            )?;
        }
        for &row in &picked {
            tx.execute(
                "INSERT INTO bank_group_row (group_id, statement_row) VALUES (?1, ?2)",
                params![id, row],
            )?;
        }
        let saved = BankGroup {
            id,
            account,
            book_lines: members,
            statement_rows: picked.into_iter().collect(),
            fee_entry,
            reason: reason.to_owned(),
            at,
            user: user.to_owned(),
        };
        audit(&tx, "match", &saved, by)?;
        tx.commit()?;
        Ok(id)
    }

    /// Undoes a group match, leaving its lines and rows open. A fee entry is reversed by a
    /// storno of the same date. Refused when any of its dates is in a closed month or year.
    pub fn undo_bank_group(&self, id: i64, by: Signature<'_>) -> Result<(), StoreError> {
        edit::require_signed(by)?;
        let tx = self.write()?;
        let group = groups(&tx)?
            .into_iter()
            .find(|group| group.id == id)
            .ok_or(ReconError::UnknownGroup(id))?;
        let dates: Vec<String> = query(
            &tx,
            "SELECT r.value_date FROM bank_group_row g \
             JOIN bank_statement_row r ON r.id = g.statement_row WHERE g.group_id = ?1 \
             UNION SELECT COALESCE(e.date, c.date) FROM bank_group_line l \
             LEFT JOIN journal_entry e ON e.id = l.entry_id \
             LEFT JOIN cash_row c ON c.id = l.cash_row WHERE l.group_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        for date in dates {
            let date = auden_core::journal::parse_date(&date)?;
            require_open_date(&tx, date)?;
        }
        for table in ["bank_group_row", "bank_group_line"] {
            tx.execute(&format!("DELETE FROM {table} WHERE group_id = ?1"), [id])?;
        }
        tx.execute("DELETE FROM bank_group WHERE id = ?1", [id])?;
        if let Some(entry) = group.fee_entry {
            // It may already have been reversed by hand.
            let reversed: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM journal_reversal WHERE entry_id = ?1)",
                [entry],
                |row| row.get(0),
            )?;
            if !reversed {
                self.reverse_in(&tx, entry, None, by)?;
            }
        }
        audit(&tx, "unmatch", &group, by)?;
        tx.commit()?;
        Ok(())
    }

    /// The active group matches of all bank accounts, oldest first.
    pub fn bank_groups(&self) -> Result<Vec<BankGroup>, StoreError> {
        let tx = self.connection().unchecked_transaction()?;
        groups(&tx)
    }

    /// Posts the fee as a final entry whose first line is on the bank's ledger account.
    /// `difference` is negative. Returns the id of the entry.
    fn post_fee(
        &self,
        conn: &Connection,
        ledger: u32,
        fee_account: u32,
        date: NaiveDate,
        difference: i64,
    ) -> Result<i64, StoreError> {
        let amount = difference.checked_neg().ok_or(ReconError::Overflow)?;
        let line = |account, side| JournalLine {
            project: None,
            account,
            side,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        let entry = JournalEntry {
            date,
            number: next_number(conn, BANK_REFERENCE)?,
            reference: BANK_REFERENCE.to_owned(),
            description: FEE_DESCRIPTION.to_owned(),
            status: EntryStatus::Open,
            lines: vec![line(ledger, Side::Credit), line(fee_account, Side::Debit)],
        };
        entry.validate()?;
        let posted = journal::post_in(conn, &entry)?;
        self.audit(conn, "journal-post", &journal::subject(&entry))?;
        Ok(posted.id)
    }
}

fn groups(conn: &Connection) -> Result<Vec<BankGroup>, StoreError> {
    let mut lines: BTreeMap<i64, Vec<BookLineId>> = BTreeMap::new();
    for (group, line) in query(
        conn,
        "SELECT group_id, entry_id, line_no, cash_row FROM bank_group_line ORDER BY rowid",
        [],
        |row| {
            let line = match row.get::<_, Option<i64>>(3)? {
                Some(cash) => BookLineId::Cash(cash),
                None => BookLineId::Journal {
                    entry: row.get(1)?,
                    line: row.get(2)?,
                },
            };
            Ok((row.get::<_, i64>(0)?, line))
        },
    )? {
        lines.entry(group).or_default().push(line);
    }
    let mut rows: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (group, statement_row) in query(
        conn,
        "SELECT group_id, statement_row FROM bank_group_row ORDER BY statement_row",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)),
    )? {
        rows.entry(group).or_default().push(statement_row);
    }
    query(
        conn,
        "SELECT id, bank, branch, number, fee_entry, reason, matched_at, matched_by \
         FROM bank_group ORDER BY id",
        [],
        |row| {
            let id = row.get(0)?;
            Ok(BankGroup {
                id,
                account: BankAccount {
                    bank: row.get(1)?,
                    branch: row.get(2)?,
                    number: row.get(3)?,
                },
                book_lines: lines.get(&id).cloned().unwrap_or_default(),
                statement_rows: rows.get(&id).cloned().unwrap_or_default(),
                fee_entry: row.get(4)?,
                reason: row.get(5)?,
                at: row.get(6)?,
                user: row.get(7)?,
            })
        },
    )
}

fn audit(
    conn: &Connection,
    action: &str,
    group: &BankGroup,
    by: Signature<'_>,
) -> Result<(), StoreError> {
    let join = |items: Vec<String>| items.join(" ");
    conn.execute(
        "INSERT INTO bank_group_audit (at, user, action, group_id, book_lines, statement_rows, \
         fee_entry, reason, os_user, channel) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
         (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![
            chrono::Local::now().to_rfc3339(),
            by.user.trim(),
            action,
            group.id,
            join(group.book_lines.iter().map(ToString::to_string).collect()),
            join(
                group
                    .statement_rows
                    .iter()
                    .map(ToString::to_string)
                    .collect()
            ),
            group.fee_entry,
            by.reason.trim(),
        ],
    )?;
    Ok(())
}
