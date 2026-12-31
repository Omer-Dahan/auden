//! Manual closing, reopening and cancellation of issued documents, and cancellation of receipts
//! and deposits. Every action leaves an audit row, written in the same transaction.

use auden_core::account::Side;
use auden_core::credit_note::LABEL;
use auden_core::deposit::DepositKind;
use auden_core::document::DocumentKind;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::money::format_agorot;
use auden_core::receipt::ReceiptError;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Allocation, BookDb, Document, StoreError, document, journal, receipt};

/// Prefix of the journal reference of a reversing entry.
const CANCEL: &str = "ביטול";

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("חובה לציין סיבה")]
    EmptyReason,
    #[error("חובה לציין את שם המשתמש")]
    EmptyUser,
    #[error("המסמך מבוטל")]
    Cancelled,
    #[error("אי אפשר לבטל מסמך היסטורי שיובא. אפשר לבטל את ריצת הייבוא כולה")]
    Historical,
    #[error("תאריך הביטול לא יכול להיות מוקדם מתאריך המסמך")]
    BeforeDocument,
    #[error("למסמך יש חשבונית זיכוי, אי אפשר לבטל אותו")]
    Credited,
    #[error("המסמך סגור חלקית או במלואו, יש לבטל את הסגירה לפני ביטול המסמך")]
    Closed,
    #[error("יש מסמך פעיל שמפנה למסמך זה, יש לבטל אותו קודם")]
    Referenced,
    #[error("לא נמצאה {LABEL} מספר {0}")]
    CreditNotFound(u32),
    #[error("המסמך לא נסגר כנגד {0}")]
    NotClosedBy(String),
    #[error("יתרת הזכות של המסמך כבר שימשה לסגירת מסמך אחר, יש לבטל קודם את הסגירה ההיא")]
    CreditInUse,
    #[error("קבלה {0} מבוטלת")]
    ReceiptCancelled(u32),
    #[error("הפקדה {0} מבוטלת")]
    DepositCancelled(u32),
    #[error(
        "קבלה {receipt} כוללת כסף שהופקד בהפקדת {kind} {deposit}, יש לבטל את ההפקדה לפני הקבלה"
    )]
    Deposited {
        receipt: u32,
        kind: &'static str,
        deposit: u32,
    },
    #[error("קבלה {0} כבר הומרה לחשבונית מס/קבלה מספר {1}")]
    PaymentInvoiced(u32, u32),
    #[error("קבלה {0} כבר סוגרת מסמכים, אפשר להפיק חשבונית רק מתשלום שלא נוצל")]
    PaymentUsed(u32),
    #[error("החשבונית הופקה מקבלה {0}, אי אפשר לפתוח אותה. אפשר לבטל את החשבונית")]
    PaymentInvoiceReopen(u32),
    #[error("מקבלה {0} הופקה חשבונית מס/קבלה מספר {1}, יש לבטל אותה קודם")]
    ReceiptInvoiced(u32, u32),
    #[error("יש הפקדת מזומן והפקדת צ'קים מספר {0}, יש לציין --type")]
    AmbiguousDeposit(u32),
}

/// What closes a document: money of a receipt, or money returned by a credit note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseSource {
    Receipt(u32),
    CreditNote(u32),
}

impl CloseSource {
    fn label(self) -> String {
        match self {
            Self::Receipt(number) => format!("קבלה {number}"),
            Self::CreditNote(number) => format!("{LABEL} {number}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditAction {
    Close,
    Reopen,
    Cancel,
}

impl AuditAction {
    fn code(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Reopen => "reopen",
            Self::Cancel => "cancel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    pub action: AuditAction,
    pub kind: DocumentKind,
    pub number: u32,
    pub reason: String,
    /// The receipt or credit note of a closing or a reopening.
    pub source: Option<String>,
    pub amount: Option<i64>,
}

/// Who acts on which document, and why.
struct Act<'a> {
    user: &'a str,
    action: AuditAction,
    kind: DocumentKind,
    number: u32,
    reason: &'a str,
}

impl BookDb {
    /// Closes part of an open document against a receipt or a credit note of its customer.
    pub fn close_manual(
        &self,
        allocation: Allocation,
        source: CloseSource,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        require_signed(user, reason)?;
        let tx = self.write()?;
        match source {
            CloseSource::Receipt(receipt) => self.allocate(&tx, receipt, &allocation)?,
            CloseSource::CreditNote(credit) => self.allocate_credit(&tx, credit, &allocation)?,
        }
        let act = Act {
            user,
            action: AuditAction::Close,
            kind: allocation.kind,
            number: allocation.number,
            reason,
        };
        audit(&tx, &act, Some((source, allocation.amount)))?;
        tx.commit()?;
        Ok(())
    }

    /// Reverses the latest closing of the document by `source` and returns its amount. Other
    /// closings stay as they are.
    pub fn reopen_document(
        &self,
        kind: DocumentKind,
        number: u32,
        source: CloseSource,
        user: &str,
        reason: &str,
    ) -> Result<i64, StoreError> {
        require_signed(user, reason)?;
        let tx = self.write()?;
        let document = self.find_document(kind, number)?;
        if let Some(receipt) = self.payment_receipt(&document)?
            && source == CloseSource::Receipt(receipt)
        {
            return Err(AdminError::PaymentInvoiceReopen(receipt).into());
        }
        let (table, column, source_number) = match source {
            CloseSource::Receipt(number) => ("receipt_closing", "receipt_number", number),
            CloseSource::CreditNote(number) => ("credit_closing", "credit_number", number),
        };
        let (id, amount): (i64, i64) = tx
            .query_row(
                &format!(
                    "SELECT id, amount FROM {table} WHERE document_id = ?1 AND {column} = ?2 \
                     ORDER BY id DESC LIMIT 1"
                ),
                params![document.id, source_number],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| AdminError::NotClosedBy(source.label()))?;
        tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
        if unused_surplus(&tx, document.id)? < 0 {
            return Err(AdminError::CreditInUse.into());
        }
        let act = Act {
            user,
            action: AuditAction::Reopen,
            kind,
            number,
            reason,
        };
        audit(&tx, &act, Some((source, amount)))?;
        tx.commit()?;
        Ok(amount)
    }

    /// Cancels an issued document. It stays in the books under its number, owes nothing and,
    /// when it was posted, gets a reversing journal entry dated `date`.
    pub fn cancel_document(
        &self,
        kind: DocumentKind,
        number: u32,
        date: NaiveDate,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        if reason.trim().is_empty() {
            return Err(AdminError::EmptyReason.into());
        }
        let tx = self.write()?;
        self.cancel_within(&tx, kind, number, date, user, reason)?;
        tx.commit()?;
        Ok(())
    }

    /// The work of [`Self::cancel_document`] inside a transaction of the caller.
    pub(crate) fn cancel_within(
        &self,
        tx: &Connection,
        kind: DocumentKind,
        number: u32,
        date: NaiveDate,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let document = self.find_document(kind, number)?;
        if document.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        // Its entry came from the source and is not one this can safely reverse.
        if document.historical {
            return Err(AdminError::Historical.into());
        }
        if date < document.content.date {
            return Err(AdminError::BeforeDocument.into());
        }
        if document.credited > 0 {
            return Err(AdminError::Credited.into());
        }
        let exists = |sql: &str| -> rusqlite::Result<bool> {
            tx.query_row(sql, [document.id], |row| row.get(0))
        };
        // The invoice of a deferred payment lets its receipt go, which frees the money again.
        if let Some(receipt) = self.payment_receipt(&document)? {
            release_payment(tx, &document, receipt, user, reason)?;
        }
        if exists("SELECT EXISTS (SELECT 1 FROM document_closing WHERE document_id = ?1)")? {
            return Err(AdminError::Closed.into());
        }
        if exists(
            "SELECT EXISTS (SELECT 1 FROM document WHERE source_id = ?1 \
             AND id NOT IN (SELECT document_id FROM document_cancellation))",
        )? {
            return Err(AdminError::Referenced.into());
        }
        if document.posted {
            reverse_entry(tx, kind.label(), number, date, reason)?;
        }
        tx.execute(
            "INSERT INTO document_cancellation (document_id, date, reason) VALUES (?1, ?2, ?3)",
            params![document.id, date.to_string(), reason.trim()],
        )?;
        let act = Act {
            user,
            action: AuditAction::Cancel,
            kind,
            number,
            reason,
        };
        audit(tx, &act, None)?;
        Ok(())
    }

    /// Cancels a receipt. It stays in the books under its number, the documents it closed are
    /// open again and, when it was posted, it gets a reversing journal entry dated `date`.
    /// Money that was deposited keeps the receipt until the deposit is cancelled.
    pub fn cancel_receipt(
        &self,
        number: u32,
        date: NaiveDate,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        require_signed(user, reason)?;
        let tx = self.write()?;
        let receipt = self.receipt(number)?;
        if receipt.cancelled_on.is_some() {
            return Err(AdminError::ReceiptCancelled(number).into());
        }
        if date < receipt.content.date {
            return Err(AdminError::BeforeDocument.into());
        }
        let deposit: Option<(String, u32)> = tx
            .query_row(
                "SELECT kind, number FROM deposit_line \
                 WHERE receipt_number = ?1 AND cancelled = 0 ORDER BY kind, number LIMIT 1",
                [number],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((kind, deposit)) = deposit {
            return Err(AdminError::Deposited {
                receipt: number,
                kind: kind.parse::<DepositKind>()?.label(),
                deposit,
            }
            .into());
        }
        if let Some(invoice) = self.live_payment_invoice(number)? {
            return Err(AdminError::ReceiptInvoiced(number, invoice).into());
        }
        release_closings(&tx, number, user, reason)?;
        reverse_entry(&tx, receipt::REFERENCE, number, date, reason)?;
        tx.execute(
            "INSERT INTO receipt_cancellation (receipt_number, date, at, user, reason) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                number,
                date.to_string(),
                chrono::Local::now().to_rfc3339(),
                user.trim(),
                reason.trim(),
            ],
        )?;
        receipt::open_cancellation_report(&tx, number)?;
        tx.commit()?;
        Ok(())
    }

    /// Cancels a deposit and reverses its journal entry as of `date`. Its receipt lines may be
    /// deposited again, under a new number.
    pub fn cancel_deposit(
        &self,
        kind: DepositKind,
        number: u32,
        date: NaiveDate,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        require_signed(user, reason)?;
        let tx = self.write()?;
        let deposit = self.deposit(kind, number)?;
        if deposit.cancelled_on.is_some() {
            return Err(AdminError::DepositCancelled(number).into());
        }
        if date < deposit.date {
            return Err(AdminError::BeforeDocument.into());
        }
        reverse_entry(
            &tx,
            &format!("הפקדת {}", kind.label()),
            number,
            date,
            reason,
        )?;
        tx.execute(
            "INSERT INTO deposit_cancellation (kind, number, date, at, user, reason) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                kind.code(),
                number,
                date.to_string(),
                chrono::Local::now().to_rfc3339(),
                user.trim(),
                reason.trim(),
            ],
        )?;
        tx.execute(
            "UPDATE deposit_line SET cancelled = 1 WHERE kind = ?1 AND number = ?2",
            params![kind.code(), number],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The audit log, oldest first.
    pub fn audit_log(&self) -> Result<Vec<AuditRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT at, user, action, kind, number, reason, source, amount \
             FROM audit_log ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(AuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                // The table's CHECK allows no other value.
                action: match row.get::<_, String>(2)?.as_str() {
                    "close" => AuditAction::Close,
                    "reopen" => AuditAction::Reopen,
                    _ => AuditAction::Cancel,
                },
                kind: row
                    .get::<_, String>(3)?
                    .parse()
                    .map_err(|err| receipt::conversion(3, err))?,
                number: row.get(4)?,
                reason: row.get(5)?,
                source: row.get(6)?,
                amount: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn allocate_credit(
        &self,
        conn: &Connection,
        credit: u32,
        allocation: &Allocation,
    ) -> Result<(), StoreError> {
        let target = self.closable_target(allocation)?;
        let (original, customer, amount): (i64, i64, i64) = conn
            .query_row(
                "SELECT d.id, d.customer, n.amount - COALESCE((SELECT SUM(amount) \
                 FROM credit_closing WHERE credit_number = n.number), 0) \
                 FROM credit_note n JOIN document d ON d.id = n.document_id WHERE n.number = ?1",
                [credit],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(AdminError::CreditNotFound(credit))?;
        if customer != target.content.customer {
            let (kind, number) = (allocation.kind.label(), allocation.number);
            return Err(ReceiptError::OtherCustomer(kind, number).into());
        }
        let available = amount.min(unused_surplus(conn, original)?).max(0);
        if allocation.amount > available {
            return Err(ReceiptError::ExceedsReceipt {
                amount: format_agorot(allocation.amount),
                available: format_agorot(available),
            }
            .into());
        }
        receipt::require_balance(conn, &target, allocation.amount)?;
        conn.execute(
            "INSERT INTO credit_closing (credit_number, document_id, amount) VALUES (?1, ?2, ?3)",
            params![credit, target.id, allocation.amount],
        )?;
        Ok(())
    }
}

/// What was paid on a document and credited afterwards, less what already closes others.
fn unused_surplus(conn: &Connection, document: i64) -> Result<i64, StoreError> {
    let surplus = conn.query_row(
        "SELECT MAX(0, MIN(closed, closed + credited - total)) - used FROM (SELECT total, \
         COALESCE((SELECT SUM(amount) FROM document_closing WHERE document_id = ?1), 0) AS closed, \
         COALESCE((SELECT SUM(amount) FROM credit_note WHERE document_id = ?1), 0) AS credited, \
         COALESCE((SELECT SUM(c.amount) FROM credit_closing c JOIN credit_note n \
         ON n.number = c.credit_number WHERE n.document_id = ?1), 0) AS used \
         FROM document WHERE id = ?1)",
        [document],
        |row| row.get(0),
    )?;
    Ok(surplus)
}

pub(crate) fn reversed(lines: Vec<JournalLine>) -> Vec<JournalLine> {
    lines
        .into_iter()
        .map(|line| JournalLine {
            side: match line.side {
                Side::Debit => Side::Credit,
                Side::Credit => Side::Debit,
            },
            ..line
        })
        .collect()
}

pub(crate) fn require_signed(user: &str, reason: &str) -> Result<(), AdminError> {
    if reason.trim().is_empty() {
        return Err(AdminError::EmptyReason);
    }
    if user.trim().is_empty() {
        return Err(AdminError::EmptyUser);
    }
    Ok(())
}

/// Posts the mirror image of the entry stored under the pair, if there is one.
fn reverse_entry(
    conn: &Connection,
    reference: &str,
    number: u32,
    date: NaiveDate,
    reason: &str,
) -> Result<(), StoreError> {
    let lines = journal::entry_lines(conn, reference, number)?;
    if lines.is_empty() {
        return Ok(());
    }
    let entry = JournalEntry {
        date,
        reference: format!("{CANCEL} {reference}"),
        number,
        description: format!("{CANCEL} {reference} {number}: {}", reason.trim()),
        status: EntryStatus::Open,
        lines: reversed(lines),
    };
    entry.validate()?;
    document::require_free(conn, &entry)?;
    journal::insert(conn, &entry)?;
    Ok(())
}

/// Removes the closing of an invoice by the payment it was issued from.
fn release_payment(
    conn: &Connection,
    invoice: &Document,
    receipt: u32,
    user: &str,
    reason: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "DELETE FROM receipt_closing WHERE document_id = ?1 AND receipt_number = ?2",
        params![invoice.id, receipt],
    )?;
    let act = Act {
        user,
        action: AuditAction::Reopen,
        kind: invoice.content.kind,
        number: invoice.number.unwrap_or_default(),
        reason,
    };
    let closing = (CloseSource::Receipt(receipt), invoice.totals.total);
    audit(conn, &act, Some(closing))
}

/// Removes everything the receipt closes, logging each document as reopened.
fn release_closings(
    conn: &Connection,
    receipt: u32,
    user: &str,
    reason: &str,
) -> Result<(), StoreError> {
    let mut statement = conn.prepare(
        "SELECT d.id, d.kind, d.number, c.amount FROM receipt_closing c \
         JOIN document d ON d.id = c.document_id WHERE c.receipt_number = ?1 ORDER BY c.id",
    )?;
    let closings = statement
        .query_map([receipt], |row| {
            let kind: DocumentKind = row
                .get::<_, String>(1)?
                .parse()
                .map_err(|err| receipt::conversion(1, err))?;
            Ok((row.get::<_, i64>(0)?, kind, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    conn.execute(
        "DELETE FROM receipt_closing WHERE receipt_number = ?1",
        [receipt],
    )?;
    for (document, kind, number, amount) in closings {
        if unused_surplus(conn, document)? < 0 {
            return Err(AdminError::CreditInUse.into());
        }
        let act = Act {
            user,
            action: AuditAction::Reopen,
            kind,
            number,
            reason,
        };
        audit(conn, &act, Some((CloseSource::Receipt(receipt), amount)))?;
    }
    Ok(())
}

fn audit(
    conn: &Connection,
    act: &Act<'_>,
    closing: Option<(CloseSource, i64)>,
) -> Result<(), StoreError> {
    if act.user.trim().is_empty() {
        return Err(AdminError::EmptyUser.into());
    }
    conn.execute(
        "INSERT INTO audit_log (at, user, action, kind, number, reason, source, amount, os_user, channel) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
        params![
            chrono::Local::now().to_rfc3339(),
            act.user.trim(),
            act.action.code(),
            act.kind.code(),
            act.number,
            act.reason.trim(),
            closing.map(|(source, _)| source.label()),
            closing.map(|(_, amount)| amount),
        ],
    )?;
    Ok(())
}
