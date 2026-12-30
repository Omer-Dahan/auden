//! Repository for card matching. The lines are journal lines; the rules of a group are in the
//! core, this module loads the lines, stores the groups and logs who changed them.

use std::collections::{BTreeMap, BTreeSet};

use auden_core::account::Side;
use auden_core::card_match::{
    CardLine, LineId, MatchGroup, card_state, check_group, propose_pairs,
};
use auden_core::document::DocumentKind;
use auden_core::journal::{JournalError, parse_date};
use auden_core::report::{Period, balance_side};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::receipt::{self, conversion};
use crate::{BookDb, Cell, PurchaseKind, ReportPeriod, ReportTable, StoreError, cheque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMatchAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    /// `match` or `unmatch`.
    pub action: String,
    pub match_id: i64,
    pub account: u32,
    /// The lines of the group, as `j12.1 j40.2`.
    pub lines: String,
    /// Empty when none was given.
    pub reason: String,
}

const LINES: &str = "SELECT l.entry_id, l.line_no, l.account, e.date, e.status, l.side, l.amount \
     FROM journal_line l JOIN journal_entry e ON e.id = l.entry_id";

impl BookDb {
    /// Marks the lines as matched with each other and returns the number of the match.
    pub fn match_card_lines(&self, lines: &[LineId], user: &str) -> Result<i64, StoreError> {
        let user = checked_user(user)?;
        let tx = self.write()?;
        let mut found = Vec::with_capacity(lines.len());
        for &id in lines {
            let line = tx
                .query_row(
                    &format!("{LINES} WHERE l.entry_id = ?1 AND l.line_no = ?2"),
                    [id.entry, id.line],
                    card_line,
                )
                .optional()?
                .ok_or(StoreError::CardLineNotFound(id))?;
            found.push(line);
        }
        let matched: BTreeSet<LineId> = groups(&tx, None)?
            .into_iter()
            .flat_map(|group| group.lines)
            .collect();
        check_group(&found, &matched)?;

        // A group that passed the check has lines, all of one account.
        let id = insert_match(&tx, "manual", found[0].account, lines, user)?;
        tx.commit()?;
        Ok(id)
    }

    /// The matches [`Self::auto_match_card`] would make, as debit and credit. Writes nothing.
    pub fn propose_card_matches(
        &self,
        account: u32,
        window: u32,
    ) -> Result<Vec<[LineId; 2]>, StoreError> {
        let tx = self.connection().unchecked_transaction()?;
        proposals(&tx, &self.card_lines(account)?, account, window)
    }

    /// Makes the proposed matches, all of them or none, and returns their numbers and lines.
    pub fn auto_match_card(
        &self,
        account: u32,
        window: u32,
        user: &str,
    ) -> Result<Vec<(i64, [LineId; 2])>, StoreError> {
        let user = checked_user(user)?;
        let tx = self.write()?;
        let pairs = proposals(&tx, &self.card_lines(account)?, account, window)?;
        let mut made = Vec::with_capacity(pairs.len());
        for pair in pairs {
            made.push((insert_match(&tx, "auto", account, &pair, user)?, pair));
        }
        tx.commit()?;
        Ok(made)
    }

    /// Removes a match, leaving its lines unmatched and an audit row behind. A reason is
    /// required when one of the lines is dated in a closed year or month.
    pub fn unmatch_card_lines(&self, id: i64, user: &str, reason: &str) -> Result<(), StoreError> {
        let user = checked_user(user)?;
        let reason = reason.trim();
        let tx = self.write()?;
        let account: u32 = tx
            .query_row(
                "SELECT account FROM card_match WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::CardMatchNotFound(id))?;
        let closed: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM card_match_line m \
             JOIN journal_entry e ON e.id = m.entry_id \
             JOIN closed_period p ON e.date >= p.first_day AND e.date < p.next_day \
             WHERE m.match_id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if closed && reason.is_empty() {
            return Err(StoreError::CardUnmatchReason);
        }
        let lines: Vec<LineId> = groups(&tx, None)?
            .into_iter()
            .filter(|group| group.id == id)
            .flat_map(|group| group.lines)
            .collect();
        tx.execute("DELETE FROM card_match_line WHERE match_id = ?1", [id])?;
        tx.execute("DELETE FROM card_match WHERE id = ?1", [id])?;
        let at = chrono::Local::now().to_rfc3339();
        audit(&tx, &at, user, "unmatch", id, account, &lines, reason)?;
        tx.commit()?;
        Ok(())
    }

    /// All the journal lines of `account`, drafts included, oldest first.
    pub fn card_lines(&self, account: u32) -> Result<Vec<CardLine>, StoreError> {
        let mut statement = self.connection().prepare(&format!(
            "{LINES} WHERE l.account = ?1 ORDER BY e.date, e.id, l.line_no"
        ))?;
        let rows = statement.query_map([account], card_line)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The active matches of `account`, oldest first.
    pub fn card_matches(&self, account: u32) -> Result<Vec<MatchGroup>, StoreError> {
        groups(self.connection(), Some(account))
    }

    /// The matched groups and the open lines of `account` as of `to`, adding up to the balance
    /// of the ledger. Whatever of that balance no open line explains, such as an opening balance
    /// typed for a year, gets a row of its own.
    pub fn card_match_table(&self, account: u32, to: NaiveDate) -> Result<ReportTable, StoreError> {
        let control = self.ledger(account, Period::new(to, to)?)?.closing;
        let lines = self.card_lines(account)?;
        let groups = self.card_matches(account)?;
        let state = card_state(account, &lines, &groups, to)?;
        let mut statement = self
            .connection()
            .prepare("SELECT reference FROM journal_entry WHERE id = ?1")?;
        let mut table = ReportTable::new(
            &["מצב", "שורה", "תאריך", "אסמכתא", "חובה", "זכות"],
            ReportPeriod::AsOf(to),
        );
        let mut row = |status: String, line: &CardLine| -> Result<(), StoreError> {
            let reference: String = statement.query_row([line.id.entry], |row| row.get(0))?;
            let [debit, credit] = sides(line.side, line.amount);
            table.row(vec![
                Cell::Text(status),
                Cell::Code(line.id.to_string()),
                Cell::Code(line.date.to_string()),
                Cell::Text(reference),
                debit,
                credit,
            ]);
            Ok(())
        };
        for group in groups.iter().filter(|g| state.groups.contains(&g.id)) {
            for line in lines.iter().filter(|line| group.lines.contains(&line.id)) {
                row(format!("התאמה {}", group.id), line)?;
            }
        }
        for line in &state.unmatched {
            row("פתוחה".to_owned(), line)?;
        }

        // The groups balance, so the open lines carry the whole balance of the lines.
        let unexplained = control
            .checked_sub(state.balance())
            .ok_or(JournalError::Overflow)?;
        let mut open = [0_i64; 2];
        let mut add = |side: Side, amount: i64| {
            let sum = &mut open[usize::from(side == Side::Credit)];
            *sum = sum.checked_add(amount).ok_or(JournalError::Overflow)?;
            Ok::<_, JournalError>(())
        };
        for line in &state.unmatched {
            add(line.side, line.amount)?;
        }
        if let Some(side) = balance_side(unexplained) {
            let amount = unexplained.saturating_abs();
            add(side, amount)?;
            let [debit, credit] = sides(side, amount);
            table.row(vec![
                Cell::text("יתרת פתיחה שאינה מפורטת בשורות"),
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                debit,
                credit,
            ]);
        }
        table.empty = table.rows.is_empty();
        let [debit, credit] = open;
        let mut summary = |label: &str, debit: Cell, credit: Cell| {
            table.summary(vec![
                Cell::text(label),
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                debit,
                credit,
            ]);
        };
        summary("סה\"כ פתוחות", Cell::Money(debit), Cell::Money(credit));
        let [debit, credit] = match balance_side(control) {
            Some(side) => sides(side, control.saturating_abs()),
            None => [Cell::Money(0), Cell::Money(0)],
        };
        summary("יתרת הכרטסת", debit, credit);
        Ok(table)
    }

    /// Oldest first.
    pub fn card_match_audit_log(&self) -> Result<Vec<CardMatchAuditRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT at, user, action, match_id, account, lines, reason \
             FROM card_match_audit ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(CardMatchAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                action: row.get(2)?,
                match_id: row.get(3)?,
                account: row.get(4)?,
                lines: row.get(5)?,
                reason: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// The debit and credit cells of an amount.
fn sides(side: Side, amount: i64) -> [Cell; 2] {
    match side {
        Side::Debit => [Cell::Money(amount), Cell::Empty],
        Side::Credit => [Cell::Empty, Cell::Money(amount)],
    }
}

/// Amounts are stored positive, with the side of the line next to them.
fn card_line(row: &rusqlite::Row<'_>) -> rusqlite::Result<CardLine> {
    Ok(CardLine {
        id: LineId {
            entry: row.get(0)?,
            line: row.get(1)?,
        },
        account: row.get(2)?,
        date: parse_date(&row.get::<_, String>(3)?).map_err(|err| conversion(3, err))?,
        status: row
            .get::<_, String>(4)?
            .parse()
            .map_err(|err| conversion(4, err))?,
        side: row
            .get::<_, String>(5)?
            .parse()
            .map_err(|err| conversion(5, err))?,
        amount: row.get(6)?,
        currency: None,
    })
}

fn groups(conn: &Connection, account: Option<u32>) -> Result<Vec<MatchGroup>, StoreError> {
    let mut statement = conn.prepare(
        "SELECT m.id, l.entry_id, l.line_no FROM card_match m \
         JOIN card_match_line l ON l.match_id = m.id \
         WHERE ?1 IS NULL OR m.account = ?1 ORDER BY m.id, l.entry_id, l.line_no",
    )?;
    let rows = statement.query_map([account], |row| {
        let line = LineId {
            entry: row.get(1)?,
            line: row.get(2)?,
        };
        Ok((row.get::<_, i64>(0)?, line))
    })?;
    let mut groups = BTreeMap::<i64, Vec<LineId>>::new();
    for row in rows {
        let (id, line) = row?;
        groups.entry(id).or_default().push(line);
    }
    Ok(groups
        .into_iter()
        .map(|(id, lines)| MatchGroup { id, lines })
        .collect())
}

fn insert_match(
    conn: &Connection,
    source: &str,
    account: u32,
    lines: &[LineId],
    user: &str,
) -> Result<i64, StoreError> {
    let at = chrono::Local::now().to_rfc3339();
    conn.execute(
        "INSERT INTO card_match (account, source, matched_at, matched_by) \
         VALUES (?1, ?2, ?3, ?4)",
        params![account, source, at, user],
    )?;
    let id = conn.last_insert_rowid();
    for line in lines {
        conn.execute(
            "INSERT INTO card_match_line (entry_id, line_no, match_id) VALUES (?1, ?2, ?3)",
            params![line.entry, line.line, id],
        )?;
    }
    audit(conn, &at, user, "match", id, account, lines, "")?;
    Ok(id)
}

fn proposals(
    conn: &Connection,
    lines: &[CardLine],
    account: u32,
    window: u32,
) -> Result<Vec<[LineId; 2]>, StoreError> {
    let matched: BTreeSet<LineId> = groups(conn, Some(account))?
        .into_iter()
        .flat_map(|group| group.lines)
        .collect();
    let mut customers = BTreeMap::new();
    for line in lines {
        if let Some(customer) = entry_customer(conn, line.id.entry)? {
            customers.insert(line.id, customer);
        }
    }
    Ok(propose_pairs(lines, &matched, &customers, window))
}

/// The customer or supplier of the record that produced the entry, or the record it cancels.
/// Manual entries and deposits have none.
fn entry_customer(conn: &Connection, entry: i64) -> Result<Option<i64>, StoreError> {
    let historical = conn
        .query_row(
            "SELECT d.customer FROM historical_document h \
             JOIN document d ON d.id = h.document_id WHERE h.entry_id = ?1",
            [entry],
            |row| row.get(0),
        )
        .optional()?;
    if historical.is_some() {
        return Ok(historical);
    }
    let (reference, number): (String, u32) = conn.query_row(
        "SELECT reference, number FROM journal_entry WHERE id = ?1",
        [entry],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let reference = reference.strip_prefix("ביטול ").unwrap_or(&reference);
    let purchase = [PurchaseKind::SelfInvoice, PurchaseKind::ImportDeclaration]
        .into_iter()
        .find(|kind| kind.label() == reference);
    let (query, kind) = if reference == receipt::REFERENCE {
        ("SELECT customer FROM receipt WHERE number = ?1", None)
    } else if reference == cheque::PAYMENT {
        (
            "SELECT supplier FROM supplier_payment WHERE number = ?1",
            None,
        )
    } else if reference == auden_core::expense::LABEL {
        (
            "SELECT supplier FROM expense_invoice WHERE number = ?1",
            None,
        )
    } else if reference == auden_core::credit_note::LABEL {
        (
            "SELECT d.customer FROM credit_note c JOIN document d ON d.id = c.document_id \
             WHERE c.number = ?1",
            None,
        )
    } else if let Some(purchase) = purchase {
        (
            "SELECT supplier FROM purchase_document WHERE number = ?1 AND kind = ?2",
            Some(purchase.code()),
        )
    } else if let Ok(document) = reference.parse::<DocumentKind>() {
        (
            "SELECT customer FROM document WHERE number = ?1 AND kind = ?2",
            Some(document.code()),
        )
    } else {
        return Ok(None);
    };
    let found = match kind {
        Some(kind) => conn.query_row(query, params![number, kind], |row| row.get(0)),
        None => conn.query_row(query, [number], |row| row.get(0)),
    };
    Ok(found.optional()?)
}

fn checked_user(user: &str) -> Result<&str, StoreError> {
    let user = user.trim();
    if user.is_empty() {
        return Err(StoreError::CardMatchUser);
    }
    Ok(user)
}

#[allow(clippy::too_many_arguments)]
fn audit(
    conn: &Connection,
    at: &str,
    user: &str,
    action: &str,
    match_id: i64,
    account: u32,
    lines: &[LineId],
    reason: &str,
) -> Result<(), StoreError> {
    let lines: Vec<String> = lines.iter().map(LineId::to_string).collect();
    conn.execute(
        "INSERT INTO card_match_audit (at, user, action, match_id, account, lines, reason, \
             os_user, channel) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![at, user, action, match_id, account, lines.join(" "), reason],
    )?;
    Ok(())
}
