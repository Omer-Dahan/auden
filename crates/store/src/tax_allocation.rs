//! Repository for the allocation numbers of the tax authority. Issuing an invoice creates its row.

use auden_core::document::{DocumentContent, DocumentKind, DocumentTotals};
use auden_core::journal::parse_date;
use auden_core::tax_allocation::{
    ConfirmationNumber, Invoice, TaxAllocation, Threshold, requirement,
};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{BookDb, StoreError, customer};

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
        let card = customer::read_card(conn, content.customer)?;
        let vat_dealer = conn.query_row(
            "SELECT vat_dealer FROM customer WHERE id = ?1",
            [content.customer],
            |row| row.get(0),
        )?;
        let status = requirement(
            &Invoice {
                kind: content.kind,
                date: content.date,
                subtotal: totals.subtotal,
                vat: totals.vat,
                customer: &card.customer,
                vat_dealer,
                book_vat_exempt: self.vat_exempt(),
            },
            &read_thresholds(conn)?,
        );
        conn.execute(
            "INSERT INTO allocation (document_id, invoice_id, status) \
             VALUES (?1, lower(hex(randomblob(16))), ?2)",
            params![document, status.code()],
        )?;
        Ok(())
    }
}

fn read_thresholds(conn: &Connection) -> Result<Vec<Threshold>, StoreError> {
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
