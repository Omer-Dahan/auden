//! Repository for the allocation numbers of the tax authority. Issuing an invoice creates its row,
//! and a number or a decision the user reports by hand updates it.

use auden_core::document::{DocumentContent, DocumentKind, DocumentTotals};
use auden_core::journal::parse_date;
use auden_core::money::format_agorot;
use auden_core::tax_allocation::{
    AllocationStatus, ConfirmationNumber, Decision, Invoice, TaxAllocation, Threshold, requirement,
};
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{AdminError, BookDb, StoreError, customer, doc_admin, document};

/// The source of a number typed by the user, the only kind that stays correctable.
const MANUAL: &str = "manual";

#[derive(Debug, thiserror::Error)]
pub enum AllocationError {
    #[error("מספר הקצאה שייך רק לחשבונית מס או לחשבונית מס/קבלה")]
    NotInvoice,
    #[error("המספר לא הוזן ידנית ולכן אי אפשר לשנות אותו")]
    Locked,
    #[error("אין החלטה לרשום: {0}")]
    NothingToDecide(&'static str),
}

/// A checked invoice with its allocation state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationEntry {
    pub kind: DocumentKind,
    pub number: u32,
    pub date: NaiveDate,
    pub allocation: TaxAllocation,
    /// A number that did not come from the user cannot be replaced.
    pub locked: bool,
}

impl BookDb {
    /// `None` for a document that was never checked.
    pub fn tax_allocation(&self, document: i64) -> Result<Option<TaxAllocation>, StoreError> {
        let allocation = self
            .connection()
            .query_row(
                "SELECT document_id, invoice_id, action, status, confirmation_number, decision \
                 FROM allocation WHERE document_id = ?1",
                [document],
                from_row,
            )
            .optional()?;
        Ok(allocation)
    }

    /// Every checked invoice: the ones waiting for a number first, then the other open ones,
    /// the settled ones and those that need none. Oldest first within each.
    pub fn allocations(&self) -> Result<Vec<AllocationEntry>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT a.document_id, a.invoice_id, a.action, a.status, a.confirmation_number, \
             a.decision, a.source, d.kind, d.number, d.date FROM allocation a \
             JOIN document d ON d.id = a.document_id ORDER BY d.date, d.number",
        )?;
        let mut entries = statement
            .query_map([], |row| {
                let invalid = |column, err| customer::conversion(column, Type::Text, err);
                Ok(AllocationEntry {
                    allocation: from_row(row)?,
                    locked: row
                        .get::<_, Option<String>>(6)?
                        .is_some_and(|source| source != MANUAL),
                    kind: row
                        .get::<_, String>(7)?
                        .parse()
                        .map_err(|err| invalid(7, err))?,
                    number: row.get(8)?,
                    date: parse_date(&row.get::<_, String>(9)?)
                        .map_err(|err| customer::conversion(9, Type::Text, err))?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| urgency(entry.allocation.status));
        Ok(entries)
    }

    /// Records a number the user got from the authority, or corrects one typed before. An
    /// invoice that was never checked gets its row here.
    pub fn set_allocation_number(
        &self,
        document: i64,
        number: &ConfirmationNumber,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let invoice = document::read_document(&tx, document)?;
        if !matches!(
            invoice.content.kind,
            DocumentKind::TaxInvoice | DocumentKind::InvoiceReceipt
        ) {
            return Err(AllocationError::NotInvoice.into());
        }
        if invoice.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        let old: Option<(Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT confirmation_number, source FROM allocation WHERE document_id = ?1",
                [document],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (old, source) = old.unwrap_or_default();
        if source.is_some_and(|source| source != MANUAL) {
            return Err(AllocationError::Locked.into());
        }
        if old.as_deref() == Some(number.as_str()) {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO allocation \
             (document_id, invoice_id, status, confirmation_number, source, approved_at) \
             VALUES (?1, lower(hex(randomblob(16))), ?2, ?3, ?4, ?5) \
             ON CONFLICT (document_id) DO UPDATE SET status = excluded.status, \
             confirmation_number = excluded.confirmation_number, source = excluded.source, \
             approved_at = excluded.approved_at, error_code = NULL, error_text = NULL",
            params![
                document,
                AllocationStatus::Approved.code(),
                number.as_str(),
                MANUAL,
                chrono::Local::now().to_rfc3339(),
            ],
        )?;
        let subject = format!(
            "{} {} {} -> {}",
            invoice.content.kind.code(),
            invoice.number.unwrap_or_default(),
            old.as_deref().unwrap_or("-"),
            number.as_str(),
        );
        self.audit(&tx, "allocation-set", &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// Records the choice the user already reported to the authority after a refusal.
    /// Cancelling and reversing the charge also cancel the invoice, dated as the invoice.
    pub fn record_decision(
        &self,
        document: i64,
        decision: Decision,
        user: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        use AllocationStatus::{DecisionPending, DecisionSent, Error, Pending, Refused, Unknown};

        doc_admin::require_signed(user, reason)?;
        let tx = self.write()?;
        let invoice = document::read_document(&tx, document)?;
        let current = self.tax_allocation(document)?;
        let current = current.ok_or(AllocationError::NothingToDecide("המסמך לא נבדק"))?;
        // Going on without a number, or a hearing, may still be followed by another choice.
        let open = match current.status {
            Pending | Unknown | Error | Refused | DecisionPending => true,
            DecisionSent => {
                matches!(
                    current.decision,
                    Some(Decision::Continue | Decision::Hearing)
                ) && current.decision != Some(decision)
            }
            _ => false,
        };
        if !open {
            return Err(AllocationError::NothingToDecide(current.status.label()).into());
        }
        let number = invoice.number.unwrap_or_default();
        let cancels = matches!(decision, Decision::Cancel | Decision::Reverse);
        if cancels && invoice.cancelled_on.is_none() {
            let (kind, date) = (invoice.content.kind, invoice.content.date);
            self.cancel_within(&tx, kind, number, date, user, reason)?;
        }
        tx.execute(
            "UPDATE allocation SET status = ?2, decision = ?3, decided_at = ?4, \
             decision_sent_at = ?4 WHERE document_id = ?1",
            params![
                document,
                DecisionSent.code(),
                decision.code(),
                chrono::Local::now().to_rfc3339(),
            ],
        )?;
        let subject = format!(
            "{} {number} {} {}: {}",
            invoice.content.kind.code(),
            decision.code(),
            user.trim(),
            reason.trim(),
        );
        self.audit(&tx, "allocation-decide", &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// Adds the threshold of a date, or replaces it.
    pub fn set_threshold(&self, threshold: Threshold) -> Result<(), StoreError> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO allocation_threshold (from_date, amount) VALUES (?1, ?2) \
             ON CONFLICT (from_date) DO UPDATE SET amount = excluded.amount",
            params![threshold.from.to_string(), threshold.amount],
        )?;
        let subject = format!("{} {}", threshold.from, format_agorot(threshold.amount));
        self.audit(&tx, "allocation-threshold", &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// The thresholds of the book, oldest first.
    pub fn thresholds(&self) -> Result<Vec<Threshold>, StoreError> {
        read_thresholds(self.connection())
    }

    /// Runs inside the issuing transaction. Only tax invoices get a row.
    pub(crate) fn create_tax_allocation(
        &self,
        conn: &Connection,
        document: i64,
        content: &DocumentContent,
        totals: DocumentTotals,
    ) -> Result<(), StoreError> {
        if !matches!(
            content.kind,
            DocumentKind::TaxInvoice | DocumentKind::InvoiceReceipt
        ) {
            return Ok(());
        }
        let status = self.required_status(conn, content, totals)?;
        conn.execute(
            "INSERT INTO allocation (document_id, invoice_id, status) \
             VALUES (?1, lower(hex(randomblob(16))), ?2)",
            params![document, status.code()],
        )?;
        Ok(())
    }

    /// Re-evaluates the open allocations of a customer whose card changed: the ones still
    /// waiting for details or for a number. A request that may have reached the authority,
    /// and a settled row, stay as they are.
    pub(crate) fn recheck_tax_allocations(
        &self,
        conn: &Connection,
        customer: i64,
    ) -> Result<(), StoreError> {
        use AllocationStatus::{Error, NeedsDetails, Pending};

        let mut statement = conn.prepare(
            "SELECT a.document_id, a.status FROM allocation a \
             JOIN document d ON d.id = a.document_id \
             WHERE d.customer = ?1 AND a.status IN (?2, ?3, ?4)",
        )?;
        let open = statement
            .query_map(
                params![customer, NeedsDetails.code(), Pending.code(), Error.code()],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, old) in open {
            let document = document::read_document(conn, id)?;
            let status = self.required_status(conn, &document.content, document.totals)?;
            // A failed request stays failed while a number is still needed.
            if status.code() == old || (old == Error.code() && status == Pending) {
                continue;
            }
            conn.execute(
                "UPDATE allocation SET status = ?2 WHERE document_id = ?1",
                params![id, status.code()],
            )?;
        }
        Ok(())
    }

    fn required_status(
        &self,
        conn: &Connection,
        content: &DocumentContent,
        totals: DocumentTotals,
    ) -> Result<AllocationStatus, StoreError> {
        let card = customer::read_card(conn, content.customer)?;
        Ok(requirement(
            &Invoice {
                kind: content.kind,
                date: content.date,
                subtotal: totals.subtotal,
                vat: totals.vat,
                customer: &card.customer,
                book_vat_exempt: self.vat_exempt(),
            },
            &read_thresholds(conn)?,
        ))
    }
}

fn urgency(status: AllocationStatus) -> u8 {
    match status {
        AllocationStatus::Pending => 0,
        AllocationStatus::Unknown => 1,
        AllocationStatus::Error => 2,
        AllocationStatus::NeedsDetails => 3,
        AllocationStatus::Refused => 4,
        AllocationStatus::DecisionPending => 5,
        AllocationStatus::DecisionSent => 6,
        AllocationStatus::Approved => 7,
        AllocationStatus::NotRequired => 8,
    }
}

pub(crate) fn read_thresholds(conn: &Connection) -> Result<Vec<Threshold>, StoreError> {
    let mut statement =
        conn.prepare("SELECT from_date, amount FROM allocation_threshold ORDER BY from_date")?;
    let rows = statement.query_map([], |row| {
        let from = parse_date(&row.get::<_, String>(0)?)
            .map_err(|err| customer::conversion(0, Type::Text, err))?;
        Ok(Threshold {
            from,
            amount: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<TaxAllocation> {
    let invalid = |column, err| customer::conversion(column, Type::Text, err);
    Ok(TaxAllocation {
        document: row.get(0)?,
        invoice_id: row.get(1)?,
        action: row.get(2)?,
        status: row
            .get::<_, String>(3)?
            .parse()
            .map_err(|err| invalid(3, err))?,
        confirmation_number: row
            .get::<_, Option<String>>(4)?
            .map(|value| ConfirmationNumber::parse(&value))
            .transpose()
            .map_err(|err| invalid(4, err))?,
        decision: row
            .get::<_, Option<String>>(5)?
            .map(|value| value.parse())
            .transpose()
            .map_err(|err| invalid(5, err))?,
    })
}
