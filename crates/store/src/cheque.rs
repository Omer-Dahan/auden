//! Repository for cheques: due date corrections, issued cheques and the report by due month.

use auden_core::cheque::{
    ChequeDirection, ChequeError, ChequeRecord, ChequeReport, ChequeStatus, cheque_report,
};
use auden_core::journal::{JournalError, parse_date};
use chrono::NaiveDate;
use rusqlite::{Connection, Row, params};

use crate::receipt::conversion;
use crate::{BookDb, StoreError};

/// Which cheque a correction is about. The fields left as `None` match any cheque.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChequeSelector {
    pub number: u64,
    pub bank: Option<u32>,
    pub branch: Option<u32>,
    pub direction: Option<ChequeDirection>,
}

/// One corrected due date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChequeAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    pub direction: ChequeDirection,
    pub bank: u32,
    pub branch: u32,
    pub number: u64,
    pub old_due: NaiveDate,
    pub new_due: NaiveDate,
}

/// Where a cheque is stored.
#[derive(Clone, Copy)]
enum Key {
    Received { receipt: u32, line: u32 },
    Issued(i64),
}

const CHEQUES: &str = "SELECT 'received', l.bank, l.branch, l.cheque_number, l.due_date, \
     l.amount, c.name, COALESCE(s.status, 'active'), l.receipt_number, l.line_no \
     FROM receipt_line l JOIN receipt r ON r.number = l.receipt_number \
     JOIN customer c ON c.id = r.customer \
     LEFT JOIN received_cheque_status s \
     ON s.receipt_number = l.receipt_number AND s.line_no = l.line_no \
     WHERE l.method = 'cheque' \
     AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
     UNION ALL \
     SELECT 'issued', bank, branch, number, due_date, amount, payee, status, id, 0 \
     FROM issued_cheque";

impl BookDb {
    /// Records a cheque the business wrote.
    pub fn add_issued_cheque(&self, cheque: &ChequeRecord) -> Result<(), StoreError> {
        if cheque.party.trim().is_empty() {
            return Err(ChequeError::EmptyPayee.into());
        }
        let number = i64::try_from(cheque.number).map_err(|_| ChequeError::Details)?;
        if cheque.bank == 0 || cheque.branch == 0 || number == 0 || cheque.amount <= 0 {
            return Err(ChequeError::Details.into());
        }
        self.connection().execute(
            "INSERT INTO issued_cheque (bank, branch, number, payee, amount, due_date, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                cheque.bank,
                cheque.branch,
                number,
                cheque.party.trim(),
                cheque.amount,
                cheque.due.to_string(),
                cheque.status.code(),
            ],
        )?;
        Ok(())
    }

    /// Marks a cheque as active, bounced or cancelled. Its journal entry is not touched.
    pub fn set_cheque_status(
        &self,
        selector: ChequeSelector,
        status: ChequeStatus,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let (key, _) = find(&tx, selector)?;
        match key {
            Key::Received { receipt, line } => tx.execute(
                "INSERT INTO received_cheque_status (receipt_number, line_no, status) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT (receipt_number, line_no) DO UPDATE SET status = excluded.status",
                params![receipt, line, status.code()],
            )?,
            Key::Issued(id) => tx.execute(
                "UPDATE issued_cheque SET status = ?2 WHERE id = ?1",
                params![id, status.code()],
            )?,
        };
        tx.commit()?;
        Ok(())
    }

    /// Changes the due date of one cheque and records it in the audit log.
    pub fn set_cheque_due_date(
        &self,
        selector: ChequeSelector,
        due: NaiveDate,
        user: &str,
    ) -> Result<ChequeRecord, StoreError> {
        if user.trim().is_empty() {
            return Err(ChequeError::EmptyUser.into());
        }
        let tx = self.write()?;
        let (key, mut cheque) = find(&tx, selector)?;
        if cheque.due == due {
            return Err(ChequeError::SameDueDate(due).into());
        }
        match key {
            Key::Received { receipt, line } => tx.execute(
                "UPDATE receipt_line SET due_date = ?3 \
                 WHERE receipt_number = ?1 AND line_no = ?2",
                params![receipt, line, due.to_string()],
            )?,
            Key::Issued(id) => tx.execute(
                "UPDATE issued_cheque SET due_date = ?2 WHERE id = ?1",
                params![id, due.to_string()],
            )?,
        };
        tx.execute(
            "INSERT INTO cheque_audit (at, user, direction, bank, branch, number, old_due, \
             new_due) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                chrono::Local::now().to_rfc3339(),
                user.trim(),
                cheque.direction.code(),
                cheque.bank,
                cheque.branch,
                // Read from an INTEGER column, so it fits.
                cheque.number as i64,
                cheque.due.to_string(),
                due.to_string(),
            ],
        )?;
        tx.commit()?;
        cheque.due = due;
        Ok(cheque)
    }

    /// The received and issued cheques due between `from` and `to`, by month.
    pub fn cheque_report(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<ChequeReport, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let cheques = read_cheques(self.connection())?
            .into_iter()
            .map(|(_, cheque)| cheque)
            .collect();
        Ok(cheque_report(cheques, from, to)?)
    }

    /// The due date corrections, oldest first.
    pub fn cheque_audit_log(&self) -> Result<Vec<ChequeAuditRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT at, user, direction, bank, branch, number, old_due, new_due \
             FROM cheque_audit ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(ChequeAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                direction: direction_at(row, 2)?,
                bank: row.get(3)?,
                branch: row.get(4)?,
                number: row.get::<_, i64>(5)?.unsigned_abs(),
                old_due: date_at(row, 6)?,
                new_due: date_at(row, 7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// The single cheque the selector points at.
fn find(conn: &Connection, selector: ChequeSelector) -> Result<(Key, ChequeRecord), StoreError> {
    let mut matches = read_cheques(conn)?.into_iter().filter(|(_, c)| {
        c.number == selector.number
            && selector.bank.is_none_or(|bank| c.bank == bank)
            && selector.branch.is_none_or(|branch| c.branch == branch)
            && selector.direction.is_none_or(|d| c.direction == d)
    });
    let found = matches
        .next()
        .ok_or(ChequeError::NotFound(selector.number))?;
    if matches.next().is_some() {
        return Err(ChequeError::Ambiguous(selector.number).into());
    }
    Ok(found)
}

fn read_cheques(conn: &Connection) -> Result<Vec<(Key, ChequeRecord)>, StoreError> {
    let mut statement = conn.prepare(CHEQUES)?;
    let rows = statement.query_map([], |row| {
        let direction = direction_at(row, 0)?;
        let key = match direction {
            ChequeDirection::Received => Key::Received {
                receipt: row.get(8)?,
                line: row.get(9)?,
            },
            ChequeDirection::Issued => Key::Issued(row.get(8)?),
        };
        let cheque = ChequeRecord {
            direction,
            bank: row.get(1)?,
            branch: row.get(2)?,
            number: row.get::<_, i64>(3)?.unsigned_abs(),
            due: date_at(row, 4)?,
            amount: row.get(5)?,
            party: row.get(6)?,
            // The tables' CHECK allows only these three values.
            status: match row.get::<_, String>(7)?.as_str() {
                "bounced" => ChequeStatus::Bounced,
                "cancelled" => ChequeStatus::Cancelled,
                _ => ChequeStatus::Active,
            },
        };
        Ok((key, cheque))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn direction_at(row: &Row<'_>, column: usize) -> rusqlite::Result<ChequeDirection> {
    Ok(match row.get::<_, String>(column)?.as_str() {
        "issued" => ChequeDirection::Issued,
        _ => ChequeDirection::Received,
    })
}

fn date_at(row: &Row<'_>, column: usize) -> rusqlite::Result<NaiveDate> {
    parse_date(&row.get::<_, String>(column)?).map_err(|err| conversion(column, err))
}
