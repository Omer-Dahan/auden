//! Invoice from a deferred payment (הפקת חשבונית מתשלום דחוי): money received before any
//! invoice, a receipt that closes nothing, becomes an invoice-receipt that the receipt closes.
//! The closing is the link between the two, and it lasts as long as the invoice does.

use auden_core::document::{
    DocumentContent, DocumentError, DocumentKind, DocumentLine, DocumentTotals,
};
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::document::Pricing;
use crate::receipt::{DonationError, is_donation};
use crate::{AdminError, BookDb, Document, StoreError};

impl BookDb {
    /// Issues an invoice-receipt for the whole amount of a receipt, VAT included, and closes it
    /// with that receipt. A receipt can be converted once, and only while its money is unused.
    /// Any failure stores nothing and takes no number.
    pub fn invoice_from_payment(
        &self,
        receipt: u32,
        date: NaiveDate,
    ) -> Result<Document, StoreError> {
        let tx = self.write()?;
        let payment = self.receipt(receipt)?;
        if is_donation(&tx, receipt)? {
            return Err(DonationError::NotACustomerPayment(receipt).into());
        }
        if payment.cancelled_on.is_some() {
            return Err(AdminError::ReceiptCancelled(receipt).into());
        }
        if let Some(invoice) = self.payment_invoice(receipt)? {
            return Err(AdminError::PaymentInvoiced(receipt, invoice).into());
        }
        if payment.unallocated != payment.total {
            return Err(AdminError::PaymentUsed(receipt).into());
        }
        if date < payment.content.date {
            return Err(DocumentError::BeforeSource.into());
        }
        let subtotal = DocumentTotals::from_gross(payment.total, self.vat_rate()?)?.subtotal;
        let content = DocumentContent {
            kind: DocumentKind::InvoiceReceipt,
            date,
            due: None,
            customer: payment.content.customer,
            notes: String::new(),
            lines: vec![DocumentLine {
                project: None,
                item: None,
                description: format!("תשלום לפי קבלה {receipt}"),
                quantity: 1_000,
                unit_price: subtotal,
                sort_code: None,
            }],
        };
        let id = self.insert_draft(&tx, &content)?;
        let invoice = self.issue(&tx, id, Pricing::Gross(payment.total))?;
        tx.execute(
            "INSERT INTO receipt_closing (receipt_number, document_id, amount) \
             VALUES (?1, ?2, ?3)",
            params![receipt, invoice.id, payment.total],
        )?;
        tx.commit()?;
        Ok(invoice)
    }

    /// The receipt an invoice was issued from, if it was issued from one.
    pub fn payment_receipt(&self, document: &Document) -> Result<Option<u32>, StoreError> {
        // Only the conversion closes an invoice-receipt with a receipt.
        if document.content.kind != DocumentKind::InvoiceReceipt {
            return Ok(None);
        }
        let receipt = self
            .connection()
            .query_row(
                "SELECT receipt_number FROM receipt_closing WHERE document_id = ?1",
                [document.id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(receipt)
    }

    /// The invoice of a receipt that was not credited in full, which keeps the receipt.
    pub(crate) fn live_payment_invoice(&self, receipt: u32) -> Result<Option<u32>, StoreError> {
        let Some(number) = self.payment_invoice(receipt)? else {
            return Ok(None);
        };
        let invoice = self.find_document(DocumentKind::InvoiceReceipt, number)?;
        Ok((!invoice.is_cancelled()).then_some(number))
    }

    /// The number of the invoice issued from the receipt.
    fn payment_invoice(&self, receipt: u32) -> Result<Option<u32>, StoreError> {
        let number = self
            .connection()
            .query_row(
                "SELECT d.number FROM receipt_closing c JOIN document d ON d.id = c.document_id \
                 WHERE c.receipt_number = ?1 AND d.kind = ?2",
                params![receipt, DocumentKind::InvoiceReceipt.code()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(number)
    }
}
