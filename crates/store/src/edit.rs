//! Edits of customer cards, hand-posted journal entries and expense invoices. Every changed field
//! leaves an audit row, written in the same transaction.

use auden_core::account::Side;
use auden_core::customer::CardKind;
use auden_core::deposit::DepositKind;
use auden_core::document::DocumentKind;
use auden_core::expense::{ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget, LABEL};
use auden_core::journal::{JournalEntry, JournalLine};
use auden_core::money::format_agorot;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::{BookDb, ExpenseInvoice, PurchaseKind, StoreError, cheque, expense, journal, receipt};

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("חובה לציין את שם המשתמש")]
    EmptyUser,
    #[error("חובה לציין סיבה לעדכון")]
    EmptyReason,
    #[error("לא נמצאה פקודה עם אסמכתא {0} ומספר {1}")]
    EntryNotFound(String, u32),
    #[error("הפקודה נוצרה מ{0}. מתקנים במסמך")]
    GeneratedEntry(String),
    #[error("חשבונית מפנקס מספר {0} בוטלה או זוכתה, אי אפשר לשנות את פקודתה")]
    ReversedInvoice(u32),
    #[error(
        "הפקודה מותאמת לתנועה בדף הבנק מתאריך {0}. יש לבטל את ההתאמה לפני שינוי התאריך או השורות"
    )]
    BankMatched(String),
    #[error("לא נמצאה פקודה מספר {0}")]
    EntryIdNotFound(i64),
    #[error("פקודה מספר {0} אינה טיוטה, פקודה סופית לא נמחקת ולא נקלטת שוב")]
    NotDraft(i64),
    #[error(
        "פקודה מספר {0} סופית, בה אפשר לתקן רק את התיאור. לתיקון תאריך או שורות: journal correct"
    )]
    FinalEntry(i64),
    #[error("פקודה מספר {0} היא טיוטה, טיוטה עורכים או מוחקים ולא מבטלים בסטורנו")]
    DraftStorno(i64),
    #[error("פקודה מספר {0} כבר בוטלה בסטורנו, בפקודה מספר {1}")]
    AlreadyReversed(i64, i64),
    #[error("פקודה מספר {0} היא פקודת סטורנו, אי אפשר לבטל אותה בסטורנו נוסף")]
    StornoOfStorno(i64),
    #[error("לא צוין שינוי, לביטול בלבד: journal reverse")]
    NothingToCorrect,
    #[error("לכרטיס {0} יש מסמכי מכירה, קבלות או ריטיינרים, אי אפשר להפוך אותו לספק בלבד")]
    HasSales(i64),
    #[error("לכרטיס {0} יש חשבוניות ספק, אי אפשר להפוך אותו ללקוח בלבד")]
    HasPurchases(i64),
}

/// Who edits, and why.
#[derive(Debug, Clone, Copy)]
pub struct Signature<'a> {
    pub user: &'a str,
    pub reason: &'a str,
}

/// One cell of the card table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellEdit {
    pub card: i64,
    pub field: String,
    pub value: String,
}

/// The parts of a journal entry to replace. What is absent stays.
#[derive(Debug, Clone, Default)]
pub struct EntryEdit {
    pub date: Option<NaiveDate>,
    pub description: Option<String>,
    /// All the lines of the entry.
    pub lines: Option<Vec<JournalLine>>,
}

/// The parts of an expense invoice to replace. What is absent stays.
#[derive(Debug, Clone, Default)]
pub struct ExpenseEdit {
    pub supplier: Option<i64>,
    pub supplier_number: Option<String>,
    pub date: Option<NaiveDate>,
    pub due: Option<NaiveDate>,
    pub lines: Option<Vec<ExpenseLine>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    /// `customer`, `journal` or `expense`.
    pub entity: String,
    /// Card number, entry ID or expense invoice number.
    pub entity_id: i64,
    pub reason: String,
    pub field: String,
    pub old: String,
    pub new: String,
}

pub(crate) struct Change {
    pub(crate) field: &'static str,
    pub(crate) old: String,
    pub(crate) new: String,
}

fn change(changes: &mut Vec<Change>, field: &'static str, old: String, new: String) {
    if old != new {
        changes.push(Change { field, old, new });
    }
}

impl BookDb {
    /// Applies a table of card edits, all of them or none. Returns the number of changed fields.
    pub fn edit_customers(
        &self,
        cells: &[CellEdit],
        by: Signature<'_>,
    ) -> Result<usize, StoreError> {
        require_signed(by)?;
        let tx = self.write()?;
        let mut count = 0;
        for cell in cells {
            let mut card = self.find_customer(cell.card)?;
            let before = card.customer.kind;
            let (field, old, new) = card.customer.set_field(&cell.field, &cell.value)?;
            let mut changes = Vec::new();
            change(&mut changes, field, old, new);
            if changes.is_empty() {
                continue;
            }
            let customer = &card.customer;
            if customer.kind != before {
                require_kind(&tx, cell.card, customer.kind)?;
            }
            tx.execute(
                "UPDATE customer SET name = ?2, kind = ?3, tax_id = ?4, address = ?5, city = ?6, \
                 contact = ?7, phone = ?8, email = ?9, payment_days = ?10, withholding = ?11, \
                 active = ?12, vat_dealer = ?13 WHERE id = ?1",
                params![
                    cell.card,
                    customer.name,
                    customer.kind.code(),
                    customer.tax_id.as_ref().map(|id| id.as_str()),
                    customer.address,
                    customer.city,
                    customer.contact,
                    customer.phone,
                    customer.email,
                    customer.payment_days,
                    customer.withholding.hundredths(),
                    customer.active,
                    customer.vat_dealer,
                ],
            )?;
            audit(&tx, "customer", cell.card, by, &changes)?;
            if field == "vat-dealer" {
                self.recheck_tax_allocations(&tx, cell.card)?;
            }
            count += changes.len();
        }
        tx.commit()?;
        Ok(count)
    }

    /// Edits a draft, or the entry of a pad invoice. In a final entry posted by hand only the
    /// description changes, the rest goes through [`Self::correct`]. The result must still balance. Returns the number of changed fields.
    pub fn edit_entry(
        &self,
        reference: &str,
        number: u32,
        edit: &EntryEdit,
        by: Signature<'_>,
    ) -> Result<usize, StoreError> {
        require_signed(by)?;
        let reference = reference.trim();
        // Refused before the lookup, so that a missing entry of a source gets the same answer.
        if is_generated(reference) && reference != DocumentKind::PadInvoice.label() {
            let owner = format!("{reference} {number}");
            return Err(EditError::GeneratedEntry(owner).into());
        }
        let tx = self.write()?;
        let (id, mut entry) = tx
            .query_row(
                &format!("{} WHERE reference = ?1 AND number = ?2", journal::SELECT),
                params![reference, number],
                journal::header_from_row,
            )
            .optional()?
            .ok_or_else(|| EditError::EntryNotFound(reference.to_owned(), number))?;
        entry.lines = journal::read_lines(&tx, id)?;
        journal::require_unowned(&tx, id, &entry)?;
        let new = JournalEntry {
            date: edit.date.unwrap_or(entry.date),
            description: edit
                .description
                .as_deref()
                .map_or_else(|| entry.description.clone(), |text| text.trim().to_owned()),
            lines: edit.lines.clone().unwrap_or_else(|| entry.lines.clone()),
            ..entry.clone()
        };
        new.validate()?;
        let changes = entry_changes(&entry, &new);
        if changes.is_empty() {
            return Ok(0);
        }
        if new.date != entry.date || new.lines != entry.lines {
            journal::require_editable(&tx, id, &entry)?;
            journal::require_unmatched(&tx, id)?;
        }
        write_entry(&tx, id, &entry, &new)?;
        audit(&tx, "journal", id, by, &changes)?;
        tx.commit()?;
        Ok(changes.len())
    }

    /// Edits an expense invoice that no payment closed, and its journal entry with it. A due date
    /// that is not given follows the supplier's payment days when the date or supplier changes.
    pub fn edit_expense_invoice(
        &self,
        number: u32,
        edit: &ExpenseEdit,
        by: Signature<'_>,
    ) -> Result<ExpenseInvoice, StoreError> {
        require_signed(by)?;
        let tx = self.write()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM expense_invoice WHERE number = ?1)",
            [number],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(ExpenseError::NotFound(number).into());
        }
        let closed: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM expense_closing WHERE invoice = ?1)",
            [number],
            |row| row.get(0),
        )?;
        if closed {
            return Err(ExpenseError::Closed(number).into());
        }
        let old = expense::read_invoice(&tx, number)?;
        let mut content = old.content.clone();
        content.supplier = edit.supplier.unwrap_or(content.supplier);
        if let Some(text) = &edit.supplier_number {
            content.supplier_number = text.trim().to_owned();
        }
        content.date = edit.date.unwrap_or(content.date);
        let moved = content.supplier != old.content.supplier || content.date != old.content.date;
        content.due = edit.due.or(if moved { None } else { content.due });
        if let Some(lines) = &edit.lines {
            content.lines = lines.clone();
        }
        content.validate()?;
        let totals = content.totals()?;
        let plan = self.plan_invoice(&tx, &content, totals, Some(number))?;
        let after = ExpenseContent {
            due: Some(plan.due),
            ..content.clone()
        };
        let changes = invoice_changes(&old, &after, &plan.charges);
        if changes.is_empty() {
            return Ok(old);
        }
        tx.execute(
            "UPDATE expense_invoice SET supplier = ?2, supplier_number = ?3, date = ?4, \
             due_date = ?5, subtotal = ?6, vat = ?7, total = ?8 WHERE number = ?1",
            params![
                number,
                content.supplier,
                content.supplier_number.trim(),
                content.date.to_string(),
                plan.due.to_string(),
                totals.subtotal,
                totals.vat,
                totals.total,
            ],
        )?;
        tx.execute(
            "DELETE FROM expense_invoice_line WHERE invoice = ?1",
            [number],
        )?;
        expense::insert_lines(&tx, number, &plan.charges)?;
        let entry = plan.entry(number, &content, totals)?;
        let id: i64 = tx.query_row(
            "SELECT id FROM journal_entry WHERE reference = ?1 AND number = ?2",
            params![LABEL, number],
            |row| row.get(0),
        )?;
        let stored = JournalEntry {
            lines: journal::read_lines(&tx, id)?,
            ..entry.clone()
        };
        write_entry(&tx, id, &stored, &entry)?;
        audit(&tx, "expense", number.into(), by, &changes)?;
        let invoice = expense::read_invoice(&tx, number)?;
        tx.commit()?;
        Ok(invoice)
    }

    /// The edit log, oldest first.
    pub fn edit_audit_log(&self) -> Result<Vec<EditAuditRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT at, user, entity, entity_id, reason, field, old, new \
             FROM edit_audit ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(EditAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                entity: row.get(2)?,
                entity_id: row.get(3)?,
                reason: row.get(4)?,
                field: row.get(5)?,
                old: row.get(6)?,
                new: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

pub(crate) fn require_signed(by: Signature<'_>) -> Result<(), EditError> {
    if by.user.trim().is_empty() {
        return Err(EditError::EmptyUser);
    }
    if by.reason.trim().is_empty() {
        return Err(EditError::EmptyReason);
    }
    Ok(())
}

/// Whether entries under the reference are written by the system from a source record.
/// Only the exact references the system writes count, so that a hand-posted "הפקדת בעלים" or
/// "order" stays a manual entry.
pub(crate) fn is_generated(reference: &str) -> bool {
    if let Some(cancelled) = reference.strip_prefix("ביטול ") {
        return is_generated(cancelled);
    }
    // The parser also takes the short codes of the kinds, which are never written as references.
    let document = reference
        .parse::<DocumentKind>()
        .is_ok_and(|kind| kind.code() != reference);
    document
        || is_deposit(reference)
        || [
            receipt::REFERENCE,
            cheque::PAYMENT,
            LABEL,
            auden_core::credit_note::LABEL,
            PurchaseKind::SelfInvoice.label(),
            PurchaseKind::ImportDeclaration.label(),
        ]
        .contains(&reference)
}

/// Whether the reference is that of the entry of a deposit.
pub(crate) fn is_deposit(reference: &str) -> bool {
    reference.strip_prefix("הפקדת ").is_some_and(|kind| {
        [DepositKind::Cash, DepositKind::Cheque]
            .iter()
            .any(|deposit| deposit.label() == kind)
    })
}

/// A card keeps a kind that fits the records that refer to it.
fn require_kind(conn: &Connection, card: i64, kind: CardKind) -> Result<(), StoreError> {
    let (query, error) = match kind {
        CardKind::Both => return Ok(()),
        CardKind::Supplier => (
            "SELECT EXISTS (SELECT 1 FROM document WHERE customer = ?1) \
             OR EXISTS (SELECT 1 FROM receipt WHERE customer = ?1) \
             OR EXISTS (SELECT 1 FROM retainer WHERE customer = ?1)",
            EditError::HasSales(card),
        ),
        CardKind::Customer => (
            "SELECT EXISTS (SELECT 1 FROM expense_invoice WHERE supplier = ?1) \
             OR EXISTS (SELECT 1 FROM purchase_document WHERE supplier = ?1)",
            EditError::HasPurchases(card),
        ),
    };
    if conn.query_row(query, [card], |row| row.get(0))? {
        return Err(error.into());
    }
    Ok(())
}

/// Stores the new date, description and lines. Unchanged lines are left alone, so that a bank
/// match on them does not block an edit of the description.
fn write_entry(
    conn: &Connection,
    id: i64,
    old: &JournalEntry,
    new: &JournalEntry,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE journal_entry SET date = ?2, description = ?3 WHERE id = ?1",
        params![id, new.date.to_string(), new.description],
    )?;
    if old.lines != new.lines {
        conn.execute("DELETE FROM journal_line WHERE entry_id = ?1", [id])?;
        journal::insert_lines(conn, id, &new.lines)?;
    }
    Ok(())
}

fn entry_changes(old: &JournalEntry, new: &JournalEntry) -> Vec<Change> {
    let lines = |entry: &JournalEntry| {
        let text = entry.lines.iter().map(|line| {
            let side = match line.side {
                Side::Debit => "חובה",
                Side::Credit => "זכות",
            };
            let project = line
                .project
                .map_or_else(String::new, |code| format!(" פרויקט {code}"));
            let mut imported = String::new();
            if let Some(date) = line.value_date {
                imported += &format!(" תאריך ערך {date}");
            }
            if let Some(reference) = &line.second_reference {
                imported += &format!(" אסמכתא 2 {reference}");
            }
            if let Some(code) = line.sort_code {
                imported += &format!(" קוד מיון {code}");
            }
            format!(
                "{side} {} {}{project}{imported}",
                line.account,
                format_agorot(line.amount)
            )
        });
        text.collect::<Vec<_>>().join("; ")
    };
    let mut changes = Vec::new();
    let (before, after) = (old.date.to_string(), new.date.to_string());
    change(&mut changes, "date", before, after);
    let (before, after) = (old.description.clone(), new.description.clone());
    change(&mut changes, "description", before, after);
    change(&mut changes, "lines", lines(old), lines(new));
    changes
}

fn invoice_changes(
    old: &ExpenseInvoice,
    new: &ExpenseContent,
    charges: &[(u32, &ExpenseLine)],
) -> Vec<Change> {
    let text = |account: u32, line: &ExpenseLine| {
        let sort = match line.target {
            ExpenseTarget::SortCode(code) => format!(" מיון {code}"),
            ExpenseTarget::Account(_) => String::new(),
        };
        format!(
            "{}|{}|{account}{sort}|{}|{}",
            line.description.trim(),
            format_agorot(line.amount),
            line.vat_rate,
            format_agorot(line.vat),
        )
    };
    let before = old.accounts.iter().zip(&old.content.lines);
    let before: Vec<_> = before.map(|(&account, line)| text(account, line)).collect();
    let after: Vec<_> = charges
        .iter()
        .map(|&(account, line)| text(account, line))
        .collect();
    let mut changes = Vec::new();
    let was = &old.content;
    change(
        &mut changes,
        "supplier",
        was.supplier.to_string(),
        new.supplier.to_string(),
    );
    change(
        &mut changes,
        "supplier_number",
        was.supplier_number.clone(),
        new.supplier_number.trim().to_owned(),
    );
    let date = |date: Option<NaiveDate>| date.map_or_else(String::new, |d| d.to_string());
    change(
        &mut changes,
        "date",
        date(Some(was.date)),
        date(Some(new.date)),
    );
    change(&mut changes, "due", date(was.due), date(new.due));
    change(&mut changes, "lines", before.join("; "), after.join("; "));
    changes
}

pub(crate) fn audit(
    conn: &Connection,
    entity: &str,
    id: i64,
    by: Signature<'_>,
    changes: &[Change],
) -> Result<(), StoreError> {
    let at = chrono::Local::now().to_rfc3339();
    for change in changes {
        conn.execute(
            "INSERT INTO edit_audit (at, user, entity, entity_id, reason, field, old, new, os_user, channel) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
            params![
                at,
                by.user.trim(),
                entity,
                id,
                by.reason.trim(),
                change.field,
                change.old,
                change.new,
            ],
        )?;
    }
    Ok(())
}
