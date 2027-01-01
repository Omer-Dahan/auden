//! Repository for bank reconciliation. The book lines of a bank account are the posted journal
//! lines of its ledger account. A single-entry business has the rows of its cash book instead,
//! which name no bank account and so may be matched in any of them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use auden_core::account::Side;
use auden_core::bank_recon::{
    BookLine, BookLineId, MAX_WINDOW_DAYS, ReconError, Reconciliation, StatementItem, check_match,
    sum,
};
use auden_core::deposit::DepositError;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine, parse_date};
use auden_core::report::Period;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::export::{Cell, ReportPeriod, ReportTable};
use crate::receipt::conversion;
use crate::{BankAccount, BookDb, StoreError, cheque, edit, journal};

/// The reference of an entry made from a statement row that has none of its own.
pub(crate) const BANK_REFERENCE: &str = "בנק";

/// An active match, with who made it and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankMatch {
    pub id: i64,
    pub book_line: BookLineId,
    pub statement_row: i64,
    pub at: String,
    pub user: String,
}

/// A book line and a statement row that have no other candidate than each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankProposal {
    pub book_line: BookLineId,
    pub statement_row: i64,
}

/// A book line that is free to be matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenBookLine {
    pub line: BookLine,
    /// The date a statement row is compared with.
    pub date: NaiveDate,
    /// The card of the receipt or supplier payment that posted the entry.
    pub party: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BankOpenItems {
    pub lines: Vec<OpenBookLine>,
    pub rows: Vec<StatementItem>,
}

/// What saving an entry from a statement row stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankEntry {
    pub entry: i64,
    pub match_id: i64,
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
    /// Empty when none was given.
    pub reason: String,
    /// The day window of a match. None for an unmatch, and for matches made before it was kept.
    pub window: Option<u32>,
}

impl BookDb {
    /// Matches a book line to a statement row of the same amount, dated at most `window` days
    /// apart, and returns the id of the match. The line of a cheque to a supplier is dated by the
    /// due date of the cheque. Neither date may be in a closed month or year.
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
        let matches = links(&tx)?;
        if matches.iter().any(|found| found.book_line == book_line) {
            return Err(ReconError::BookLineMatched(book_line).into());
        }
        if matches.iter().any(|found| found.statement_row == row.id) {
            return Err(ReconError::StatementLineMatched(row.id).into());
        }
        let date = compared_date(&due_dates(&tx)?, &line);
        check_match((date, line.amount), (row.date, row.amount), window)?;
        require_open_date(&tx, line.date)?;
        require_open_date(&tx, row.date)?;
        let id = insert_match(&tx, book_line, row.id, window, user)?;
        tx.commit()?;
        Ok(id)
    }

    /// The pairs of open lines that could be matched with no choice to make: equal amounts, at
    /// most `window` days apart, neither date closed, and no second candidate on either side.
    /// Nothing is stored. A proposal is approved with [`Self::match_bank_line`].
    pub fn bank_proposals(
        &self,
        account: BankAccount,
        window: u32,
    ) -> Result<Vec<BankProposal>, StoreError> {
        if window > MAX_WINDOW_DAYS {
            return Err(ReconError::WindowTooWide(window).into());
        }
        let open = self.bank_open_items(account)?;
        let book: Vec<_> = open
            .lines
            .iter()
            .map(|open| (open.line.id, open.date, open.line.amount))
            .collect();
        let rows: Vec<&StatementItem> = open.rows.iter().collect();
        let fits = |line: &(BookLineId, NaiveDate, i64), row: &StatementItem| {
            check_match((line.1, line.2), (row.date, row.amount), window).is_ok()
        };
        Ok(book
            .iter()
            .filter_map(|line| {
                let row = only(rows.iter().filter(|row| fits(line, row)))?;
                only(book.iter().filter(|other| fits(other, row)))?;
                Some(BankProposal {
                    book_line: line.0,
                    statement_row: row.id,
                })
            })
            .collect())
    }

    /// The lines and rows that a match may still take: in no match of any account, and not
    /// dated in a closed month or year.
    pub fn bank_open_items(&self, account: BankAccount) -> Result<BankOpenItems, StoreError> {
        let open = self.bank_reconciliation(account, last_date())?;
        let tx = self.connection().unchecked_transaction()?;
        let due = due_dates(&tx)?;
        let parties = entry_parties(&tx)?;
        // A line matched to a row of another account is not open here.
        let matched = links(&tx)?;
        let mut lines = Vec::new();
        for line in open.unmatched_book {
            if !matched.iter().any(|found| found.book_line == line.id)
                && closed_at(&tx, line.date)?.is_none()
            {
                let party = match line.id {
                    BookLineId::Journal { entry, .. } => parties.get(&entry).copied(),
                    BookLineId::Cash(_) => None,
                };
                lines.push(OpenBookLine {
                    date: compared_date(&due, &line),
                    party,
                    line,
                });
            }
        }
        let mut rows = Vec::new();
        for row in open.unmatched_statement {
            if closed_at(&tx, row.date)?.is_none() {
                rows.push(row);
            }
        }
        Ok(BankOpenItems { lines, rows })
    }

    /// The entry a statement row calls for, to be completed or changed before it is saved with
    /// [`Self::post_bank_entry`]: the date of the row, its reference with the next free number,
    /// the amount on the bank's ledger account and against it on `contra`. Nothing is stored.
    pub fn bank_row_entry(
        &self,
        account: BankAccount,
        statement_row: i64,
        contra: u32,
    ) -> Result<JournalEntry, StoreError> {
        if self.single_entry() {
            return Err(ReconError::SingleEntry.into());
        }
        let conn = self.connection();
        let ledger = ledger_of(conn, account)?;
        let row = statement_row_of(conn, account, statement_row)?;
        let amount = i64::try_from(row.amount.unsigned_abs()).map_err(|_| ReconError::Overflow)?;
        let (bank_side, contra_side) = if row.amount < 0 {
            (Side::Credit, Side::Debit)
        } else {
            (Side::Debit, Side::Credit)
        };
        let line = |account, side| JournalLine {
            project: None,
            account,
            side,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        let own = row.reference.trim();
        // A reference of the documents the system numbers may not be taken by hand.
        let reference = if own.is_empty() || edit::is_generated(own) {
            BANK_REFERENCE
        } else {
            own
        };
        Ok(JournalEntry {
            date: row.date,
            number: next_number(conn, reference)?,
            reference: reference.to_owned(),
            description: row.description,
            status: EntryStatus::Open,
            lines: vec![line(ledger, bank_side), line(contra, contra_side)],
        })
    }

    /// Posts an entry for a statement row and matches the two, both or neither. The entry is
    /// always posted as final, under the next free number of its reference, and must have one
    /// line on the bank's ledger account, of the amount of the row. A row is consumed once.
    pub fn post_bank_entry(
        &self,
        account: BankAccount,
        statement_row: i64,
        entry: &JournalEntry,
        window: u32,
        user: &str,
    ) -> Result<BankEntry, StoreError> {
        let user = checked_user(user)?;
        if self.single_entry() {
            return Err(ReconError::SingleEntry.into());
        }
        let tx = self.write()?;
        let ledger = ledger_of(&tx, account)?;
        let row = statement_row_of(&tx, account, statement_row)?;
        if links(&tx)?
            .iter()
            .any(|found| found.statement_row == row.id)
        {
            return Err(ReconError::StatementLineMatched(row.id).into());
        }
        let reference = entry.reference.trim();
        if edit::is_generated(reference) {
            return Err(StoreError::ReservedReference(reference.to_owned()));
        }
        let entry = JournalEntry {
            number: next_number(&tx, reference)?,
            status: EntryStatus::Open,
            ..entry.clone()
        };
        entry.validate()?;
        let mut bank_lines = (1_i64..)
            .zip(&entry.lines)
            .filter(|(_, line)| line.account == ledger);
        let (line_no, line) = only(&mut bank_lines).ok_or(ReconError::BankLineCount)?;
        let amount = match line.side {
            Side::Debit => line.amount,
            Side::Credit => -line.amount,
        };
        check_match((entry.date, amount), (row.date, row.amount), window)?;
        require_open_date(&tx, entry.date)?;
        require_open_date(&tx, row.date)?;
        let posted = journal::post_in(&tx, &entry)?;
        self.audit(&tx, "journal-post", &journal::subject(&entry))?;
        let book_line = BookLineId::Journal {
            entry: posted.id,
            line: line_no,
        };
        let match_id = insert_match(&tx, book_line, row.id, window, user)?;
        tx.commit()?;
        Ok(BankEntry {
            entry: posted.id,
            match_id,
        })
    }

    /// The open lines of both sides as of `to`, followed by the balances. Amounts are signed,
    /// positive is money into the account.
    pub fn bank_recon_table(
        &self,
        account: BankAccount,
        to: NaiveDate,
    ) -> Result<ReportTable, StoreError> {
        let report = self.bank_reconciliation(account, to)?;
        let mut table = ReportTable::new(
            &["צד", "שורה", "תאריך", "אסמכתא", "תיאור", "סכום"],
            ReportPeriod::AsOf(to),
        );
        let cells = |side: &str, id: String, date: NaiveDate, reference, description, amount| {
            vec![
                Cell::text(side),
                Cell::Code(id),
                Cell::Code(date.to_string()),
                Cell::Text(reference),
                Cell::Text(description),
                Cell::Money(amount),
            ]
        };
        let difference = report.difference()?;
        let unexplained = report.unexplained()?;
        for line in report.unmatched_book {
            table.row(cells(
                "ספרים",
                line.id.to_string(),
                line.date,
                line.reference,
                line.description,
                line.amount,
            ));
        }
        for row in report.unmatched_statement {
            table.row(cells(
                "דף בנק",
                row.id.to_string(),
                row.date,
                row.reference,
                row.description,
                row.amount,
            ));
        }
        table.empty = table.rows.is_empty();
        for (label, amount) in [
            ("יתרה בספרים", report.book_balance),
            ("יתרה בדף הבנק", report.statement_balance),
            ("הפרש (ספרים פחות בנק)", difference),
            ("לא מוסבר בתנועות הפתוחות", unexplained),
        ] {
            table.summary(vec![
                Cell::text(label),
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Money(amount),
            ]);
        }
        Ok(table)
    }

    /// Removes a match, leaving both of its lines unmatched and an audit row behind. A reason
    /// is required when one of the lines is dated in a closed year or month.
    pub fn unmatch_bank_line(&self, id: i64, user: &str, reason: &str) -> Result<(), StoreError> {
        let user = checked_user(user)?;
        let reason = reason.trim();
        let tx = self.write()?;
        let found = self
            .bank_matches()?
            .into_iter()
            .find(|found| found.id == id)
            .ok_or(ReconError::UnknownMatch(id))?;
        let closed: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM bank_match m \
             JOIN bank_statement_row r ON r.id = m.statement_row \
             LEFT JOIN journal_entry e ON e.id = m.entry_id \
             LEFT JOIN cash_row c ON c.id = m.cash_row \
             JOIN closed_period p ON (r.value_date >= p.first_day AND r.value_date < p.next_day) \
                 OR (COALESCE(e.date, c.date) >= p.first_day \
                     AND COALESCE(e.date, c.date) < p.next_day) \
             WHERE m.id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if closed && reason.is_empty() {
            return Err(ReconError::ReasonRequired.into());
        }
        tx.execute("DELETE FROM bank_match WHERE id = ?1", [id])?;
        let at = chrono::Local::now().to_rfc3339();
        audit(
            &tx,
            &at,
            user,
            "unmatch",
            id,
            found.book_line,
            found.statement_row,
            reason,
            None,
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
            "SELECT at, user, action, match_id, book_line, statement_row, reason, window_days \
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
                    reason: row.get(6)?,
                    window: row.get(7)?,
                })
            },
        )
    }

    /// Both balances as of `to` and the lines of each side that had no counterpart by then. A
    /// match whose other side is dated after `to` leaves this side unmatched.
    ///
    /// A cancelled entry and its storno are not open once both are dated by then and neither
    /// is matched. From the date of an opening balance on, the statement balance starts from
    /// it, and earlier statement rows are part of it.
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
        let opening = tx.query_row(
            "SELECT opening_balance, opening_date FROM bank_account \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![account.bank, account.branch, account.number],
            |row| crate::bank::opening(row, 0),
        )?;
        let opening = opening.filter(|opening| opening.date <= to);
        let since = opening.map(|opening| opening.date);
        let counted = |row: &StatementItem| since.is_none_or(|since| row.date >= since);
        let statement_balance = sum(opening.map(|opening| opening.balance).into_iter().chain(
            statement
                .iter()
                .filter(|row| counted(row))
                .map(|row| row.amount),
        ))?;

        // A match counts only when all of its lines and rows are dated by then, so that the
        // two open lists explain the difference. A cash row matched in another account is
        // still settled.
        let dated_by_then: BTreeSet<i64> = query(
            &tx,
            "SELECT id FROM bank_statement_row WHERE value_date <= ?1",
            [to.to_string()],
            |row| row.get(0),
        )?
        .into_iter()
        .collect();
        let in_book: BTreeSet<BookLineId> = book.iter().map(|line| line.id).collect();
        let mut matches: BTreeMap<(Option<i64>, Option<i64>), Vec<Link>> = BTreeMap::new();
        for link in links(&tx)? {
            matches.entry(link.matched_in).or_default().push(link);
        }
        let settled: Vec<Link> = matches
            .into_values()
            .filter(|links| {
                links.iter().all(|link| {
                    in_book.contains(&link.book_line) && dated_by_then.contains(&link.statement_row)
                })
            })
            .flatten()
            .collect();
        let settled_rows: BTreeSet<i64> = settled.iter().map(|link| link.statement_row).collect();
        let settled_lines: BTreeSet<BookLineId> =
            settled.iter().map(|link| link.book_line).collect();
        let mut unmatched_book: Vec<BookLine> = book
            .iter()
            .filter(|line| !settled_lines.contains(&line.id))
            .cloned()
            .collect();
        if !self.single_entry() {
            drop_cancelled(&tx, &book, &mut unmatched_book)?;
        }
        let unmatched_statement = statement
            .into_iter()
            .filter(|row| counted(row) && !settled_rows.contains(&row.id))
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
    pub(crate) fn book_lines(
        &self,
        ledger: u32,
        to: NaiveDate,
    ) -> Result<Vec<BookLine>, StoreError> {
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

/// A line and a row that are matched to each other, in a single match or a group.
pub(crate) struct Link {
    /// The id of the group, or of the single match.
    matched_in: (Option<i64>, Option<i64>),
    pub(crate) statement_row: i64,
    pub(crate) book_line: BookLineId,
}

pub(crate) fn links(conn: &Connection) -> Result<Vec<Link>, StoreError> {
    query(
        conn,
        "SELECT group_id, match_id, statement_row, entry_id, line_no, cash_row FROM bank_linked",
        [],
        |row| {
            let book_line = match row.get::<_, Option<i64>>(5)? {
                Some(cash) => BookLineId::Cash(cash),
                None => BookLineId::Journal {
                    entry: row.get(3)?,
                    line: row.get(4)?,
                },
            };
            Ok(Link {
                matched_in: (row.get(0)?, row.get(1)?),
                statement_row: row.get(2)?,
                book_line,
            })
        },
    )
}

/// The only item, or none when there are several.
fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

/// The card behind each receipt and supplier payment entry.
fn entry_parties(conn: &Connection) -> Result<HashMap<i64, i64>, StoreError> {
    let parties = query(
        conn,
        "SELECT e.id, r.customer FROM journal_entry e \
         JOIN receipt r ON r.number = e.number WHERE e.reference = ?1 \
         UNION ALL SELECT e.id, p.supplier FROM journal_entry e \
         JOIN supplier_payment p ON p.number = e.number WHERE e.reference = ?2",
        [crate::receipt::REFERENCE, cheque::PAYMENT],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(parties.into_iter().collect())
}

/// The due date of the cheque behind each supplier payment entry.
pub(crate) fn due_dates(conn: &Connection) -> Result<HashMap<i64, NaiveDate>, StoreError> {
    let dates = query(
        conn,
        "SELECT e.id, c.due_date FROM journal_entry e \
         JOIN supplier_payment p ON p.number = e.number \
         JOIN issued_cheque c ON c.id = p.cheque WHERE e.reference = ?1",
        [cheque::PAYMENT],
        |row| {
            let due = parse_date(&row.get::<_, String>(1)?).map_err(|err| conversion(1, err))?;
            Ok((row.get(0)?, due))
        },
    )?;
    Ok(dates.into_iter().collect())
}

/// The date of a book line that a statement row is compared with.
pub(crate) fn compared_date(due: &HashMap<i64, NaiveDate>, line: &BookLine) -> NaiveDate {
    match line.id {
        BookLineId::Journal { entry, .. } => due.get(&entry).copied().unwrap_or(line.date),
        BookLineId::Cash(_) => line.date,
    }
}

/// The closed month or year that holds `date`, as the error that refuses it.
fn closed_at(conn: &Connection, date: NaiveDate) -> Result<Option<StoreError>, StoreError> {
    let date = date.to_string();
    let month: Option<String> = conn
        .query_row(
            "SELECT month FROM closed_month WHERE month = substr(?1, 1, 7)",
            [&date],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(month) = month {
        return Ok(Some(StoreError::ClosedMonth(month)));
    }
    let closed: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM closed_period WHERE ?1 >= first_day AND ?1 < next_day)",
        [&date],
        |row| row.get(0),
    )?;
    Ok(closed.then_some(StoreError::ClosedPeriod))
}

pub(crate) fn require_open_date(conn: &Connection, date: NaiveDate) -> Result<(), StoreError> {
    closed_at(conn, date)?.map_or(Ok(()), Err)
}

/// Stores a match that was checked, with its audit row.
fn insert_match(
    conn: &Connection,
    book_line: BookLineId,
    statement_row: i64,
    window: u32,
    user: &str,
) -> Result<i64, StoreError> {
    let (entry, line_no, cash) = match book_line {
        BookLineId::Journal { entry, line } => (Some(entry), Some(line), None),
        BookLineId::Cash(cash) => (None, None, Some(cash)),
    };
    let at = chrono::Local::now().to_rfc3339();
    conn.execute(
        "INSERT INTO bank_match (statement_row, entry_id, line_no, cash_row, matched_at, \
         matched_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![statement_row, entry, line_no, cash, at, user],
    )?;
    let id = conn.last_insert_rowid();
    audit(
        conn,
        &at,
        user,
        "match",
        id,
        book_line,
        statement_row,
        "",
        Some(window),
    )?;
    Ok(id)
}

pub(crate) fn next_number(conn: &Connection, reference: &str) -> Result<u32, StoreError> {
    let number = conn.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM journal_entry WHERE reference = ?1",
        [reference.trim()],
        |row| row.get(0),
    )?;
    Ok(number)
}

fn statement_row_of(
    conn: &Connection,
    account: BankAccount,
    id: i64,
) -> Result<StatementItem, StoreError> {
    statement_items(conn, account, last_date())?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| ReconError::UnknownStatementLine(id).into())
}

/// Removes from the open lines every cancelled entry and its storno that are both wholly open.
/// A storno is linked by `journal_reversal`; the cancellation of a document, receipt or deposit
/// mirrors its entry under the reference with a `ביטול` prefix and the same number.
fn drop_cancelled(
    conn: &Connection,
    book: &[BookLine],
    open: &mut Vec<BookLine>,
) -> Result<(), StoreError> {
    let pairs: Vec<(i64, i64)> = query(
        conn,
        "SELECT entry_id, storno_id FROM journal_reversal UNION ALL \
         SELECT o.id, c.id FROM journal_entry c JOIN journal_entry o \
         ON c.reference = 'ביטול ' || o.reference AND c.number = o.number",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let of = |lines: &[BookLine], entry: i64| {
        lines
            .iter()
            .filter(|line| matches!(line.id, BookLineId::Journal { entry: id, .. } if id == entry))
            .count()
    };
    for (original, storno) in pairs {
        let wholly_open = [original, storno].into_iter().all(|entry| {
            let lines = of(book, entry);
            lines > 0 && of(open, entry) == lines
        });
        if wholly_open {
            open.retain(|line| {
                !matches!(line.id, BookLineId::Journal { entry, .. }
                    if entry == original || entry == storno)
            });
        }
    }
    Ok(())
}

/// Later than any stored date. Dates are compared as text, where `NaiveDate::MAX` sorts first.
pub(crate) fn last_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default()
}

pub(crate) fn query<T>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, StoreError> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map(params, read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn checked_user(user: &str) -> Result<&str, StoreError> {
    let user = user.trim();
    if user.is_empty() {
        return Err(ReconError::EmptyUser.into());
    }
    Ok(user)
}

pub(crate) fn ledger_of(conn: &Connection, account: BankAccount) -> Result<u32, StoreError> {
    conn.query_row(
        "SELECT account FROM bank_account WHERE bank = ?1 AND branch = ?2 AND number = ?3",
        params![account.bank, account.branch, account.number],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| DepositError::UnknownBankAccount.into())
}

pub(crate) fn statement_items(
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

#[allow(clippy::too_many_arguments)]
fn audit(
    conn: &Connection,
    at: &str,
    user: &str,
    action: &str,
    match_id: i64,
    book_line: BookLineId,
    statement_row: i64,
    reason: &str,
    window: Option<u32>,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO bank_match_audit (at, user, action, match_id, book_line, statement_row, reason, window_days, \
         os_user, channel) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![
            at,
            user,
            action,
            match_id,
            book_line.to_string(),
            statement_row,
            reason,
            window
        ],
    )?;
    Ok(())
}
