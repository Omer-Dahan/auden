//! Repository for the cash book (ספר קופה) and the correction of its transaction details.

use auden_core::cash_register::{
    LineId, LineSource, RegisterError, RegisterFilter, RegisterLine, sort,
};
use auden_core::deposit::{DepositError, DepositKind};
use auden_core::journal::{JournalError, parse_date};
use auden_core::money::format_agorot;
use auden_core::receipt::{Cheque, PaymentMethod, ReceiptError};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::receipt::{DonationError, conversion, read_withheld, receipt_entry, tax_year};
use crate::{BankAccount, BookDb, StoreError};

/// What to correct. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CashEdit {
    /// The date of the whole receipt or deposit.
    pub date: Option<NaiveDate>,
    pub reference: Option<String>,
    /// The notes of the whole receipt or deposit.
    pub notes: Option<String>,
    /// Receipt lines only.
    pub amount: Option<i64>,
    /// Receipt lines only, between cash, transfer and card.
    pub method: Option<PaymentMethod>,
    /// Deposit lines only.
    pub bank_account: Option<BankAccount>,
}

/// One changed field of a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    pub line_id: String,
    pub field: String,
    pub old: String,
    pub new: String,
}

/// A change of one field, as the audit log records it.
struct Change {
    field: &'static str,
    old: String,
    new: String,
}

fn change<T: PartialEq + ToString>(
    changes: &mut Vec<Change>,
    field: &'static str,
    old: &T,
    new: Option<&T>,
) -> bool {
    let Some(new) = new.filter(|new| *new != old) else {
        return false;
    };
    changes.push(Change {
        field,
        old: old.to_string(),
        new: new.to_string(),
    });
    true
}

const RECEIPT_LINES: &str = "SELECT l.receipt_number, l.line_no, r.date, r.number, l.method, \
     l.amount, r.customer, c.name, l.bank, l.branch, l.cheque_number, l.due_date, NULL, \
     l.reference, r.notes FROM receipt_line l \
     JOIN receipt r ON r.number = l.receipt_number \
     AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
     JOIN customer c ON c.id = r.customer";

const DEPOSIT_LINES: &str = "SELECT l.receipt_number, l.line_no, d.date, d.number, l.method, \
     l.amount, r.customer, c.name, l.bank, l.branch, l.cheque_number, l.due_date, d.bank, \
     d.reference, d.notes FROM deposit_line x \
     JOIN deposit d ON d.kind = x.kind AND d.number = x.number \
     JOIN receipt_line l ON l.receipt_number = x.receipt_number AND l.line_no = x.line_no \
     AND x.cancelled = 0 JOIN receipt r ON r.number = l.receipt_number JOIN customer c ON c.id = r.customer";

impl BookDb {
    /// The lines of the cash book that pass the filter, in date order.
    pub fn cash_register(&self, filter: &RegisterFilter) -> Result<Vec<RegisterLine>, StoreError> {
        if let (Some(from), Some(to)) = (filter.from, filter.to)
            && from > to
        {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut lines = Vec::new();
        for (sql, source) in [
            (RECEIPT_LINES, LineSource::Receipt),
            (DEPOSIT_LINES, LineSource::Deposit),
        ] {
            let mut statement = self.connection().prepare(sql)?;
            for line in statement.query_map([], |row| line_from_row(row, source))? {
                let line = line?;
                if filter.matches(&line) {
                    lines.push(line);
                }
            }
        }
        sort(&mut lines);
        Ok(lines)
    }

    /// Corrects the details of one transaction and keeps its journal entry in step. Every
    /// changed field gets an audit row. Any failure changes nothing.
    pub fn edit_cash_line(
        &self,
        id: LineId,
        edit: &CashEdit,
        user: &str,
    ) -> Result<RegisterLine, StoreError> {
        if user.trim().is_empty() {
            return Err(RegisterError::EmptyUser.into());
        }
        let tx = self.write()?;
        let line = read_line(&tx, id)?;
        let changes = match id.source {
            LineSource::Receipt => edit_receipt(&tx, self, &line, edit)?,
            LineSource::Deposit => edit_deposit(&tx, &line, edit)?,
        };
        if changes.is_empty() {
            return Err(RegisterError::NothingToChange.into());
        }
        let at = chrono::Local::now().to_rfc3339();
        for change in changes {
            tx.execute(
                "INSERT INTO cash_audit (at, user, line_id, field, old, new, os_user, channel) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
                params![
                    at,
                    user.trim(),
                    id.to_string(),
                    change.field,
                    change.old,
                    change.new,
                ],
            )?;
        }
        let line = read_line(&tx, id)?;
        tx.commit()?;
        Ok(line)
    }

    /// The corrections made in the cash book, oldest first.
    pub fn cash_audit_log(&self) -> Result<Vec<CashAuditRow>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT at, user, line_id, field, old, new FROM cash_audit ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(CashAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                line_id: row.get(2)?,
                field: row.get(3)?,
                old: row.get(4)?,
                new: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn edit_receipt(
    conn: &Connection,
    book: &BookDb,
    line: &RegisterLine,
    edit: &CashEdit,
) -> Result<Vec<Change>, StoreError> {
    if edit.bank_account.is_some() {
        return Err(RegisterError::NotForReceipt.into());
    }
    let LineId {
        receipt, line: no, ..
    } = line.id;
    let mut changes = Vec::new();
    let dated = change(&mut changes, "date", &line.date, edit.date.as_ref());
    let reference = edit.reference.as_deref().map(|text| text.trim().to_owned());
    change(
        &mut changes,
        "reference",
        &line.reference,
        reference.as_ref(),
    );
    let notes = edit.notes.as_deref().map(|text| text.trim().to_owned());
    change(&mut changes, "notes", &line.notes, notes.as_ref());
    let amount = edit.amount.filter(|&amount| amount != line.amount);
    let method = edit.method.filter(|&method| method != line.method);
    if let Some(amount) = amount {
        if amount <= 0 {
            return Err(ReceiptError::NotPositive.into());
        }
        changes.push(Change {
            field: "amount",
            old: format_agorot(line.amount),
            new: format_agorot(amount),
        });
    }
    if let Some(method) = method {
        if matches!(method, PaymentMethod::Cheque(_))
            || matches!(line.method, PaymentMethod::Cheque(_))
        {
            return Err(RegisterError::ChequeMethod.into());
        }
        changes.push(Change {
            field: "method",
            old: line.method.code().to_owned(),
            new: method.code().to_owned(),
        });
    }

    let deposited: Option<String> = conn
        .query_row(
            "SELECT d.date FROM deposit_line x \
             JOIN deposit d ON d.kind = x.kind AND d.number = x.number \
             WHERE x.receipt_number = ?1 AND x.line_no = ?2 AND x.cancelled = 0",
            params![receipt, no],
            |row| row.get(0),
        )
        .optional()?;
    if deposited.is_some() && (amount.is_some() || method.is_some()) {
        return Err(RegisterError::Deposited.into());
    }
    if dated && let Some(date) = edit.date {
        // The receipt is dated for all its lines, so any deposited one limits it.
        let late: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM deposit_line x \
             JOIN deposit d ON d.kind = x.kind AND d.number = x.number \
             WHERE x.receipt_number = ?1 AND x.cancelled = 0 AND d.date < ?2)",
            params![receipt, date.to_string()],
            |row| row.get(0),
        )?;
        if late {
            return Err(RegisterError::AfterDeposit.into());
        }
    }

    if dated
        && let Some(date) = edit.date
        && let Some(donation) = book.donation_record(receipt)?
    {
        let content = book.receipt(receipt)?.content;
        let moved = content
            .payments
            .iter()
            .any(|p| tax_year(content.date, p.method) != tax_year(date, p.method));
        if moved {
            return Err(DonationError::OtherTaxYear(receipt).into());
        }
        if donation.approved {
            let status = book.institution()?.approval_on(date);
            if !status.is_valid() {
                return Err(DonationError::NoApproval(status.describe()).into());
            }
        }
    }

    conn.execute(
        "UPDATE receipt_line SET reference = COALESCE(?3, reference), \
         amount = COALESCE(?4, amount), method = COALESCE(?5, method) \
         WHERE receipt_number = ?1 AND line_no = ?2",
        params![
            receipt,
            no,
            reference,
            amount,
            method.map(PaymentMethod::code)
        ],
    )?;
    if let Some(amount) = amount {
        let others: i64 = conn.query_row(
            "SELECT COALESCE(SUM(amount), 0) FROM receipt_line \
             WHERE receipt_number = ?1 AND line_no <> ?2",
            params![receipt, no],
            |row| row.get(0),
        )?;
        let total = others
            .checked_add(amount)
            .and_then(|total| total.checked_add(read_withheld(conn, receipt).ok()?))
            .ok_or(ReceiptError::Overflow)?;
        let allocated: i64 = conn.query_row(
            "SELECT COALESCE(SUM(amount), 0) FROM receipt_closing WHERE receipt_number = ?1",
            [receipt],
            |row| row.get(0),
        )?;
        if total < allocated {
            return Err(RegisterError::BelowAllocated.into());
        }
        conn.execute(
            "UPDATE receipt SET total = ?2 WHERE number = ?1",
            params![receipt, total],
        )?;
    }
    conn.execute(
        "UPDATE receipt SET date = COALESCE(?2, date), notes = COALESCE(?3, notes) \
         WHERE number = ?1",
        params![receipt, edit.date.map(|date| date.to_string()), notes],
    )?;

    // A book without a receivable account has no journal entry for the receipt.
    let entry: Option<i64> = conn
        .query_row(
            "SELECT id FROM journal_entry WHERE reference = 'קבלה' AND number = ?1",
            [receipt],
            |row| row.get(0),
        )
        .optional()?;
    let Some(entry) = entry else {
        return Ok(changes);
    };
    if let Some(date) = edit.date {
        set_entry_date(conn, entry, date)?;
    }
    if amount.is_some() || method.is_some() {
        repost_payments(conn, book, entry, receipt)?;
    }
    Ok(changes)
}

/// Rebuilds the lines of a receipt's entry, keeping the account it credited.
fn repost_payments(
    conn: &Connection,
    book: &BookDb,
    entry: i64,
    receipt: u32,
) -> Result<(), StoreError> {
    let receivable: u32 = conn.query_row(
        "SELECT account FROM journal_line WHERE entry_id = ?1 AND side = 'credit'",
        [entry],
        |row| row.get(0),
    )?;
    let content = book.receipt(receipt)?.content;
    let lines = receipt_entry(conn, receipt, &content, receivable)?.lines;
    conn.execute("DELETE FROM journal_line WHERE entry_id = ?1", [entry])?;
    for (line_no, line) in (1_i64..).zip(lines) {
        conn.execute(
            "INSERT INTO journal_line (entry_id, line_no, account, side, amount) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![entry, line_no, line.account, line.side.code(), line.amount],
        )?;
    }
    Ok(())
}

fn edit_deposit(
    conn: &Connection,
    line: &RegisterLine,
    edit: &CashEdit,
) -> Result<Vec<Change>, StoreError> {
    if edit.amount.is_some() || edit.method.is_some() {
        return Err(RegisterError::NotForDeposit.into());
    }
    // Only cash and cheque lines can be deposited, and the deposit is of their kind.
    let kind: DepositKind = line.method.code().parse()?;
    let number = line.number;
    let mut changes = Vec::new();
    let dated = change(&mut changes, "date", &line.date, edit.date.as_ref());
    let reference = edit.reference.as_deref().map(|text| text.trim().to_owned());
    change(
        &mut changes,
        "reference",
        &line.reference,
        reference.as_ref(),
    );
    let notes = edit.notes.as_deref().map(|text| text.trim().to_owned());
    change(&mut changes, "notes", &line.notes, notes.as_ref());

    if dated && let Some(date) = edit.date {
        let early: Option<u32> = conn
            .query_row(
                "SELECT r.number FROM deposit_line x \
                 JOIN receipt r ON r.number = x.receipt_number \
                 WHERE x.kind = ?1 AND x.number = ?2 AND r.date > ?3 LIMIT 1",
                params![kind.code(), number, date.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(receipt) = early {
            return Err(DepositError::BeforeReceipt(receipt).into());
        }
    }

    let entry: i64 = conn.query_row(
        "SELECT id FROM journal_entry WHERE reference = ?1 AND number = ?2",
        params![format!("הפקדת {}", kind.label()), number],
        |row| row.get(0),
    )?;
    if let Some(bank) = edit.bank_account {
        let old = conn.query_row(
            "SELECT bank, branch, bank_number FROM deposit WHERE kind = ?1 AND number = ?2",
            params![kind.code(), number],
            |row| {
                Ok(BankAccount {
                    bank: row.get(0)?,
                    branch: row.get(1)?,
                    number: row.get(2)?,
                })
            },
        )?;
        if bank != old {
            let ledger: u32 = conn
                .query_row(
                    "SELECT account FROM bank_account \
                     WHERE bank = ?1 AND branch = ?2 AND number = ?3",
                    params![bank.bank, bank.branch, bank.number],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(DepositError::UnknownBankAccount)?;
            conn.execute(
                "UPDATE deposit SET bank = ?3, branch = ?4, bank_number = ?5 \
                 WHERE kind = ?1 AND number = ?2",
                params![kind.code(), number, bank.bank, bank.branch, bank.number],
            )?;
            conn.execute(
                "UPDATE journal_line SET account = ?2 WHERE entry_id = ?1 AND side = 'debit'",
                params![entry, ledger],
            )?;
            let text = |b: BankAccount| format!("{}|{}|{}", b.bank, b.branch, b.number);
            changes.push(Change {
                field: "bank_account",
                old: text(old),
                new: text(bank),
            });
        }
    }
    conn.execute(
        "UPDATE deposit SET date = COALESCE(?3, date), reference = COALESCE(?4, reference), \
         notes = COALESCE(?5, notes) WHERE kind = ?1 AND number = ?2",
        params![
            kind.code(),
            number,
            edit.date.map(|date| date.to_string()),
            reference,
            notes,
        ],
    )?;
    if let Some(date) = edit.date {
        set_entry_date(conn, entry, date)?;
    }
    Ok(changes)
}

fn set_entry_date(conn: &Connection, entry: i64, date: NaiveDate) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE journal_entry SET date = ?2 WHERE id = ?1",
        params![entry, date.to_string()],
    )?;
    Ok(())
}

fn read_line(conn: &Connection, id: LineId) -> Result<RegisterLine, StoreError> {
    let select = match id.source {
        LineSource::Receipt => RECEIPT_LINES,
        LineSource::Deposit => DEPOSIT_LINES,
    };
    conn.query_row(
        &format!("{select} WHERE l.receipt_number = ?1 AND l.line_no = ?2"),
        params![id.receipt, id.line],
        |row| line_from_row(row, id.source),
    )
    .optional()?
    .ok_or_else(|| RegisterError::UnknownLine(id).into())
}

fn date_at(row: &Row<'_>, column: usize) -> rusqlite::Result<NaiveDate> {
    parse_date(&row.get::<_, String>(column)?).map_err(|err| conversion(column, err))
}

fn line_from_row(row: &Row<'_>, source: LineSource) -> rusqlite::Result<RegisterLine> {
    let method = match row.get::<_, String>(4)?.as_str() {
        "cash" => PaymentMethod::Cash,
        "transfer" => PaymentMethod::BankTransfer,
        "card" => PaymentMethod::CreditCard,
        // The table's CHECK allows only one other value.
        _ => PaymentMethod::Cheque(Cheque {
            bank: row.get(8)?,
            branch: row.get(9)?,
            number: row.get::<_, i64>(10)?.unsigned_abs(),
            due: date_at(row, 11)?,
        }),
    };
    Ok(RegisterLine {
        id: LineId {
            source,
            receipt: row.get(0)?,
            line: row.get(1)?,
        },
        date: date_at(row, 2)?,
        number: row.get(3)?,
        method,
        amount: row.get(5)?,
        customer: row.get(6)?,
        customer_name: row.get(7)?,
        deposit_bank: row.get(12)?,
        reference: row.get(13)?,
        notes: row.get(14)?,
    })
}
