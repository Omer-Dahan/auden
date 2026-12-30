//! Repository for the sales documents of a book. A draft has no number and may be changed.
//! Issuing gives the next number of its type and records the document in the journal.

use auden_core::account::Side;
use auden_core::customer::CardKind;
use auden_core::document::{
    DocumentContent, DocumentError, DocumentKind, DocumentLine, DocumentTotals, check_return,
    posting,
};
use auden_core::import::History;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, parse_date};
use auden_core::money::format_agorot;
use auden_core::search::TextFilter;
use auden_core::vat::VatClass;
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use std::ops::RangeInclusive;

use crate::{AdminError, BookDb, StoreError, customer, document_type, edit, journal, project};

const SELECT: &str = "SELECT id, kind, number, date, customer, \
                      COALESCE((SELECT note FROM document_note WHERE document_id = document.id \
                       ORDER BY document_note.id DESC LIMIT 1), notes), \
                      vat_rate, subtotal, vat, total, due_date, \
                      COALESCE((SELECT SUM(amount) FROM credit_note WHERE document_id = document.id), 0), \
                      posted, \
                      (SELECT kind FROM document s WHERE s.id = document.source_id), \
                      (SELECT number FROM document s WHERE s.id = document.source_id), \
                      (SELECT kind FROM document t WHERE t.source_id = document.id \
                       AND t.kind <> 'return'), \
                      (SELECT number FROM document t WHERE t.source_id = document.id \
                       AND t.kind <> 'return'), \
                      (SELECT date FROM document_cancellation WHERE document_id = document.id), \
                      EXISTS (SELECT 1 FROM historical_document WHERE document_id = document.id) \
                      FROM document";

/// The VAT rate and the accounts that issued documents are posted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookSettings {
    /// In basis points.
    pub vat_rate: u32,
    pub receivable_account: Option<u32>,
    pub vat_account: Option<u32>,
    pub income_account: Option<u32>,
}

/// How the totals of an issued document are computed from its lines.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Pricing {
    /// VAT at the book's rate is added to the lines.
    BookRate,
    /// The VAT-inclusive total of a document issued for money already paid.
    Gross(i64),
    VatFree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub id: i64,
    /// Absent while the document is a draft.
    pub number: Option<u32>,
    pub vat_rate: u32,
    pub totals: DocumentTotals,
    /// Sum of the credit notes issued against the document, VAT included.
    pub credited: i64,
    /// Whether issuing recorded it in the journal.
    pub posted: bool,
    /// The quote or order it was converted from, or the delivery note it returns.
    pub source: Option<(DocumentKind, u32)>,
    /// The invoice a quote or an order was converted to.
    pub converted_to: Option<(DocumentKind, u32)>,
    /// The date it was cancelled on, if it was.
    pub cancelled_on: Option<NaiveDate>,
    /// Imported with its journal entry, so that issuing it posted nothing.
    pub historical: bool,
    pub content: DocumentContent,
}

impl Document {
    /// Cancelled, or credited in full. It stays in the books but takes no more receipts.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled_on.is_some() || (self.credited > 0 && self.credited >= self.totals.total)
    }
}

/// A row of the documents report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentReportRow {
    pub date: NaiveDate,
    pub kind: DocumentKind,
    pub number: u32,
    pub customer: String,
    /// VAT included, in agorot.
    pub total: i64,
    pub cancelled: bool,
}

/// A row of the imported documents report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedDocument {
    pub date: NaiveDate,
    pub reference: String,
    pub number: u32,
    pub description: String,
    pub status: EntryStatus,
    /// The account the document was received for.
    pub account: u32,
    /// The other accounts of the entry, ascending.
    pub contra: Vec<u32>,
    /// What the entry moves on `account`, in agorot.
    pub amount: i64,
    pub image: String,
}

/// A journal entry of an imported document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedEntry {
    pub image: String,
    pub entry: JournalEntry,
}

impl BookDb {
    /// Records that a posted entry came from a document of another program, whose image is at
    /// `image`. `account` is the one the document was received for.
    pub fn attach_imported_document(
        &self,
        reference: &str,
        number: u32,
        account: u32,
        image: &str,
    ) -> Result<(), StoreError> {
        let image = image.trim();
        if image.is_empty() {
            return Err(StoreError::EmptyImage);
        }
        let tx = self.write()?;
        let id: i64 = tx
            .query_row(
                "SELECT id FROM journal_entry WHERE reference = ?1 AND number = ?2",
                params![reference.trim(), number],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::EntryNotFound {
                reference: reference.trim().to_owned(),
                number,
            })?;
        if !journal::read_lines(&tx, id)?
            .iter()
            .any(|line| line.account == account)
        {
            return Err(StoreError::AccountNotInEntry(account));
        }
        let added = tx.execute(
            "INSERT INTO imported_document (entry_id, account, image) VALUES (?1, ?2, ?3) \
             ON CONFLICT (entry_id) DO NOTHING",
            params![id, account, image],
        )?;
        if added == 0 {
            return Err(StoreError::ImageAlreadyAttached);
        }
        tx.commit()?;
        Ok(())
    }

    /// The imported documents report: documents of the accounts in the range, dated within the
    /// period, both ends included, oldest first.
    pub fn imported_documents(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        accounts: RangeInclusive<u32>,
    ) -> Result<Vec<ImportedDocument>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let rows = self.imported_entries_where(
            "date BETWEEN ?1 AND ?2 AND account BETWEEN ?3 AND ?4 ORDER BY date, id",
            params![
                from.to_string(),
                to.to_string(),
                accounts.start(),
                accounts.end()
            ],
        )?;
        rows.into_iter()
            .map(|(account, ImportedEntry { image, entry })| {
                let mut amount = 0_i64;
                let mut contra = Vec::new();
                for line in &entry.lines {
                    if line.account == account {
                        // Net of both sides, so that a correcting line is not counted twice.
                        let signed = match line.side {
                            Side::Debit => line.amount,
                            Side::Credit => -line.amount,
                        };
                        amount = amount.checked_add(signed).ok_or(JournalError::Overflow)?;
                    } else {
                        contra.push(line.account);
                    }
                }
                contra.sort_unstable();
                contra.dedup();
                Ok(ImportedDocument {
                    date: entry.date,
                    reference: entry.reference,
                    number: entry.number,
                    description: entry.description,
                    status: entry.status,
                    account,
                    contra,
                    amount: amount.abs(),
                    image,
                })
            })
            .collect()
    }

    /// The journal entries report of imported documents: entries of one month whose number is
    /// within the range, by number.
    pub fn imported_document_entries(
        &self,
        year: i32,
        month: u32,
        numbers: RangeInclusive<u32>,
    ) -> Result<Vec<ImportedEntry>, StoreError> {
        let first = NaiveDate::from_ymd_opt(year, month, 1)
            .ok_or_else(|| JournalError::InvalidDate(format!("{year}-{month}")))?;
        let rows = self.imported_entries_where(
            "substr(date, 1, 7) = ?1 AND number BETWEEN ?2 AND ?3 ORDER BY number, reference",
            params![
                first.format("%Y-%m").to_string(),
                numbers.start(),
                numbers.end()
            ],
        )?;
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    }

    /// The journal entries of imported documents dated within the period, both ends included,
    /// oldest first.
    pub fn imported_entries_between(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<ImportedEntry>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let rows = self.imported_entries_where(
            "date BETWEEN ?1 AND ?2 ORDER BY date, id",
            params![from.to_string(), to.to_string()],
        )?;
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    }

    /// Imported entries with the account of each, filtered and ordered by `clause`.
    fn imported_entries_where(
        &self,
        clause: &str,
        values: impl rusqlite::Params,
    ) -> Result<Vec<(u32, ImportedEntry)>, StoreError> {
        let mut statement = self.connection().prepare(&format!(
            "SELECT id, date, reference, number, description, status, account, image \
             FROM journal_entry JOIN imported_document ON entry_id = id WHERE {clause}"
        ))?;
        let rows = statement
            .query_map(values, |row| {
                Ok((journal::header_from_row(row)?, row.get(6)?, row.get(7)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|((id, mut entry), account, image)| {
                entry.lines = journal::read_lines(self.connection(), id)?;
                Ok((account, ImportedEntry { image, entry }))
            })
            .collect()
    }

    pub fn settings(&self) -> Result<BookSettings, StoreError> {
        read_settings(self.connection())
    }

    /// Stores the settings. Documents already issued keep the rate they were issued with.
    pub fn save_settings(&self, settings: &BookSettings) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.settings = *settings;
        self.save_setup(&setup)
    }

    /// Stores a new draft and returns its id.
    pub fn add_draft(&self, content: &DocumentContent) -> Result<i64, StoreError> {
        let tx = self.write()?;
        let id = self.insert_draft(&tx, content)?;
        tx.commit()?;
        Ok(id)
    }

    /// Replaces the content of a draft.
    pub fn update_draft(&self, id: i64, content: &DocumentContent) -> Result<(), StoreError> {
        let tx = self.write()?;
        require_draft(&tx, id)?;
        let (rate, totals) = self.check(content)?;
        tx.execute(
            "UPDATE document SET kind = ?1, date = ?2, customer = ?3, notes = ?4, \
             vat_rate = ?5, subtotal = ?6, vat = ?7, total = ?8, due_date = ?9 WHERE id = ?10",
            params![
                content.kind.code(),
                content.date.to_string(),
                content.customer,
                content.notes.trim(),
                rate,
                totals.subtotal,
                totals.vat,
                totals.total,
                content.due.map(|due| due.to_string()),
                id,
            ],
        )?;
        tx.execute("DELETE FROM document_line WHERE document_id = ?1", [id])?;
        insert_lines(&tx, id, &content.lines)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_draft(&self, id: i64) -> Result<(), StoreError> {
        let tx = self.write()?;
        require_draft(&tx, id)?;
        tx.execute("DELETE FROM document WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Issues a draft. A failure leaves it a draft and takes no number.
    pub fn issue_document(&self, id: i64) -> Result<Document, StoreError> {
        let tx = self.write()?;
        let document = self.issue(&tx, id, Pricing::BookRate)?;
        tx.commit()?;
        Ok(document)
    }

    /// Stores and issues in one step, so that a failure leaves no draft behind.
    pub fn add_issued(&self, content: &DocumentContent) -> Result<Document, StoreError> {
        let tx = self.write()?;
        let id = self.insert_draft(&tx, content)?;
        let document = self.issue(&tx, id, Pricing::BookRate)?;
        tx.commit()?;
        Ok(document)
    }

    /// Issues a return of goods against the delivery note of the given number. It may not take
    /// back more than was delivered and not returned yet.
    pub fn add_return(
        &self,
        content: &DocumentContent,
        delivery: u32,
    ) -> Result<Document, StoreError> {
        if content.kind != DocumentKind::Return {
            return Err(DocumentError::NotAReturn(content.kind.label()).into());
        }
        let tx = self.write()?;
        let source = self.find_document(DocumentKind::DeliveryNote, delivery)?;
        if source.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        if content.date < source.content.date {
            return Err(DocumentError::BeforeSource.into());
        }
        if content.customer != source.content.customer {
            return Err(DocumentError::NotACustomer(content.customer).into());
        }
        let mut statement = tx.prepare(
            "SELECT id FROM document WHERE source_id = ?1 AND kind = 'return' \
             AND number IS NOT NULL \
             AND id NOT IN (SELECT document_id FROM document_cancellation)",
        )?;
        let ids = statement
            .query_map([source.id], |row| row.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        drop(statement);
        let mut returned = Vec::new();
        for id in ids {
            returned.extend(read_document(&tx, id)?.content.lines);
        }
        check_return(&source.content.lines, &returned, &content.lines)?;
        let id = self.insert_draft(&tx, content)?;
        link(&tx, id, source.id)?;
        let document = self.issue(&tx, id, Pricing::BookRate)?;
        tx.commit()?;
        Ok(document)
    }

    /// Issues a new document of type `target` with the lines of an issued quote or order.
    pub fn convert_document(
        &self,
        kind: DocumentKind,
        number: u32,
        target: DocumentKind,
        date: NaiveDate,
    ) -> Result<Document, StoreError> {
        let tx = self.write()?;
        let document = self.convert(&tx, (kind, number), target, date)?;
        tx.commit()?;
        Ok(document)
    }

    /// Batch issuing: converts each of the open quotes and orders to `target`, in the given
    /// order. All of them are issued or none.
    pub fn convert_documents(
        &self,
        sources: &[(DocumentKind, u32)],
        target: DocumentKind,
        date: NaiveDate,
    ) -> Result<Vec<Document>, StoreError> {
        let tx = self.write()?;
        let documents = sources
            .iter()
            .map(|&source| self.convert(&tx, source, target, date))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(documents)
    }

    fn convert(
        &self,
        conn: &Connection,
        (kind, number): (DocumentKind, u32),
        target: DocumentKind,
        date: NaiveDate,
    ) -> Result<Document, StoreError> {
        if !kind.converts_to(target) {
            return Err(DocumentError::NotConvertible(kind.label(), target.label()).into());
        }
        let source = self.find_document(kind, number)?;
        if source.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        if let Some((kind, number)) = source.converted_to {
            return Err(DocumentError::AlreadyConverted(kind.label(), number).into());
        }
        if source.posted {
            return Err(DocumentError::SourcePosted.into());
        }
        if date < source.content.date {
            return Err(DocumentError::BeforeSource.into());
        }
        let content = DocumentContent {
            kind: target,
            date,
            due: None,
            ..source.content
        };
        let id = self.insert_draft(conn, &content)?;
        link(conn, id, source.id)?;
        self.issue(conn, id, Pricing::BookRate)
    }

    /// Records an invoice that was written by hand, under the number it has in the pad.
    pub fn add_pad_invoice(
        &self,
        content: &DocumentContent,
        number: u32,
    ) -> Result<Document, StoreError> {
        if number == 0 {
            return Err(DocumentError::PadNumberZero.into());
        }
        let content = DocumentContent {
            kind: DocumentKind::PadInvoice,
            ..content.clone()
        };
        let tx = self.write()?;
        let id = self.insert_draft(&tx, &content)?;
        let document = self.issue_numbered(&tx, id, Pricing::BookRate, Some(number))?;
        tx.commit()?;
        Ok(document)
    }

    /// Copies an issued document to a new one dated `date`, at the current VAT rate. With
    /// `issue` it takes the next number, otherwise it stays a draft. The copy is not linked to
    /// the original.
    pub fn copy_document(
        &self,
        kind: DocumentKind,
        number: u32,
        date: NaiveDate,
        issue: bool,
    ) -> Result<Document, StoreError> {
        // A return needs a delivery note and a pad invoice a number from the pad.
        if matches!(kind, DocumentKind::Return | DocumentKind::PadInvoice) {
            return Err(DocumentError::NotCopyable(kind.label()).into());
        }
        let tx = self.write()?;
        let source = self.find_document(kind, number)?;
        let content = DocumentContent {
            date,
            due: None,
            ..source.content
        };
        let id = self.insert_draft(&tx, &content)?;
        let document = if issue {
            self.issue(&tx, id, Pricing::BookRate)?
        } else {
            read_document(&tx, id)?
        };
        tx.commit()?;
        Ok(document)
    }

    /// Changes the note of an issued document. Earlier notes are kept, with who replaced them.
    pub fn update_document_note(
        &self,
        kind: DocumentKind,
        number: u32,
        note: &str,
        user: &str,
    ) -> Result<Document, StoreError> {
        if user.trim().is_empty() {
            return Err(AdminError::EmptyUser.into());
        }
        let tx = self.write()?;
        let id = self.find_document(kind, number)?.id;
        tx.execute(
            "INSERT INTO document_note (document_id, at, user, note) VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                chrono::Local::now().to_rfc3339(),
                user.trim(),
                note.trim()
            ],
        )?;
        let document = read_document(&tx, id)?;
        tx.commit()?;
        Ok(document)
    }

    /// The documents report: issued documents of every type dated within the period, both ends
    /// included, oldest first. The filter's reference is part of the document number and its
    /// description is part of the customer's name.
    pub fn documents_report(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        filter: &TextFilter,
    ) -> Result<Vec<DocumentReportRow>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(
            "SELECT id FROM document WHERE number IS NOT NULL AND date BETWEEN ?1 AND ?2 \
             ORDER BY date, id",
        )?;
        let ids = statement
            .query_map(params![from.to_string(), to.to_string()], |row| row.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        let mut rows = Vec::new();
        for id in ids {
            let document = self.document(id)?;
            let number = document.number.unwrap_or_default();
            let customer = self.find_customer(document.content.customer)?.customer.name;
            if filter.matches(&number.to_string(), &customer, document.totals.total) {
                rows.push(DocumentReportRow {
                    date: document.content.date,
                    kind: document.content.kind,
                    number,
                    customer,
                    total: document.totals.total,
                    cancelled: document.is_cancelled(),
                });
            }
        }
        Ok(rows)
    }

    pub fn document(&self, id: i64) -> Result<Document, StoreError> {
        read_document(self.connection(), id)
    }

    /// An issued document by its type and number.
    pub fn find_document(&self, kind: DocumentKind, number: u32) -> Result<Document, StoreError> {
        let id = self
            .connection()
            .query_row(
                "SELECT id FROM document WHERE kind = ?1 AND number = ?2",
                params![kind.code(), number],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::DocumentNumberNotFound(kind.label(), number))?;
        self.document(id)
    }

    /// The number that issuing the next document of this type will give.
    pub fn next_number(&self, kind: DocumentKind) -> Result<u32, StoreError> {
        let last: Option<u32> = self
            .connection()
            .query_row(
                "SELECT last FROM document_counter WHERE kind = ?1",
                [kind.code()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(last.unwrap_or(0) + 1)
    }

    /// Issued documents of one type dated within the period, both ends included, by number.
    pub fn list_documents(
        &self,
        kind: DocumentKind,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Document>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(
            "SELECT id FROM document WHERE kind = ?1 AND number IS NOT NULL \
             AND date BETWEEN ?2 AND ?3 ORDER BY number",
        )?;
        let ids = statement
            .query_map(
                params![kind.code(), from.to_string(), to.to_string()],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<i64>, _>>()?;
        ids.into_iter().map(|id| self.document(id)).collect()
    }

    pub(crate) fn write(&self) -> Result<Transaction<'_>, StoreError> {
        // Immediate, so that two processes cannot take the same number.
        Ok(Transaction::new_unchecked(
            self.connection(),
            TransactionBehavior::Immediate,
        )?)
    }

    /// Validates the content and returns the rate that applies to it with its totals.
    fn check(&self, content: &DocumentContent) -> Result<(u32, DocumentTotals), StoreError> {
        content.validate()?;
        let card = self.find_customer(content.customer)?;
        if card.customer.kind == CardKind::Supplier {
            return Err(DocumentError::NotACustomer(card.id).into());
        }
        for number in content.lines.iter().filter_map(|line| line.item) {
            self.find_item(number)?;
        }
        let rate = self.vat_rate()?;
        Ok((rate, content.totals(rate)?))
    }

    pub(crate) fn insert_draft(
        &self,
        conn: &Connection,
        content: &DocumentContent,
    ) -> Result<i64, StoreError> {
        let (rate, totals) = self.check(content)?;
        conn.execute(
            "INSERT INTO document (kind, date, customer, notes, vat_rate, subtotal, vat, total, \
             due_date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                content.kind.code(),
                content.date.to_string(),
                content.customer,
                content.notes.trim(),
                rate,
                totals.subtotal,
                totals.vat,
                totals.total,
                content.due.map(|due| due.to_string()),
            ],
        )?;
        let id = conn.last_insert_rowid();
        insert_lines(conn, id, &content.lines)?;
        Ok(id)
    }

    /// Stores a document another program issued, linked to its journal entry, which the book
    /// already has. Number, amounts and VAT rate are the source's and nothing is posted.
    pub(crate) fn insert_historical(
        &self,
        conn: &Connection,
        content: &DocumentContent,
        number: u32,
        history: &History,
        total: i64,
    ) -> Result<i64, StoreError> {
        if !content.kind.posts_to_journal() {
            return Err(DocumentError::HistoryNotPosting(content.kind.label()).into());
        }
        // For the checks on the card and the items; its totals are at today's rate.
        self.check(content)?;
        DocumentContent::check_rate(history.vat_rate)?;
        let subtotal = content.totals(0)?.subtotal;
        if history.vat < 0 || subtotal.checked_add(history.vat) != Some(total) {
            return Err(StoreError::TotalMismatch {
                file: format_agorot(total),
                book: format_agorot(subtotal.saturating_add(history.vat)),
            });
        }
        let reference = history.reference.trim();
        let entry: Option<i64> = conn
            .query_row(
                "SELECT id FROM journal_entry \
                 WHERE reference = ?1 AND number = ?2 AND status = ?3",
                params![reference, history.number, EntryStatus::Open.code()],
                |row| row.get(0),
            )
            .optional()?;
        // An entry the book generated already has its own record, which reports count.
        let entry = entry
            .filter(|_| !edit::is_generated(reference))
            .ok_or_else(|| StoreError::EntryNotFound {
                reference: reference.to_owned(),
                number: history.number,
            })?;
        let id = self.insert_draft(conn, content)?;
        conn.execute(
            "INSERT INTO historical_document (document_id, entry_id) VALUES (?1, ?2)",
            params![id, entry],
        )?;
        let number = take_number(conn, content.kind, Some(number))?;
        // Line costs stay empty: today's item cost says nothing about an old sale.
        conn.execute(
            "UPDATE document SET number = ?1, vat_rate = ?2, subtotal = ?3, vat = ?4, \
             total = ?5, posted = 1 WHERE id = ?6",
            params![number, history.vat_rate, subtotal, history.vat, total, id],
        )?;
        Ok(id)
    }

    pub(crate) fn issue(
        &self,
        conn: &Connection,
        id: i64,
        pricing: Pricing,
    ) -> Result<Document, StoreError> {
        self.issue_numbered(conn, id, pricing, None)
    }

    /// `pad_number` is the number of a pad invoice, which the book does not choose.
    pub(crate) fn issue_numbered(
        &self,
        conn: &Connection,
        id: i64,
        pricing: Pricing,
        pad_number: Option<u32>,
    ) -> Result<Document, StoreError> {
        require_draft(conn, id)?;
        let draft = read_document(conn, id)?;
        let content = draft.content;
        if content.kind == DocumentKind::Return && draft.source.is_none() {
            return Err(DocumentError::ReturnWithoutDelivery.into());
        }
        // The rate in force now, which may differ from the one the draft was saved with.
        let (mut rate, mut totals) = self.check(&content)?;
        match pricing {
            Pricing::BookRate => {}
            Pricing::Gross(gross) => totals = DocumentTotals::from_gross(gross, rate)?,
            Pricing::VatFree => {
                rate = 0;
                totals = content.totals(rate)?;
            }
        }
        let number = take_number(conn, content.kind, pad_number)?;
        let posts = document_type::read(conn, content.kind)?.posts_to_journal;
        if posts {
            // An exempt dealer files no VAT report, so its income accounts stay as they are.
            let outside_vat = matches!(pricing, Pricing::VatFree) && !self.vat_exempt();
            record(conn, &content, number, totals, outside_vat)?;
        }
        // Before the number, after which the lines cannot change. A zero cost means none was set.
        conn.execute(
            "UPDATE document_line SET cost = (SELECT NULLIF(cost, 0) FROM item \
             WHERE number = document_line.item) WHERE document_id = ?1",
            [id],
        )?;
        conn.execute(
            "UPDATE document SET number = ?1, vat_rate = ?2, subtotal = ?3, vat = ?4, \
             total = ?5, posted = ?6, issued_at = ?7 WHERE id = ?8",
            params![
                number,
                rate,
                totals.subtotal,
                totals.vat,
                totals.total,
                posts,
                chrono::Local::now().to_rfc3339(),
                id
            ],
        )?;
        // A number given from outside is a pad's or an imported one, which is never checked.
        if pad_number.is_none() {
            self.create_tax_allocation(conn, id, &content, totals)?;
        }
        let subject = format!(
            "{} {number} {} {}",
            content.kind.code(),
            content.date,
            format_agorot(totals.total),
        );
        self.audit(conn, "document-issue", &subject)?;
        read_document(conn, id)
    }
}

pub(crate) fn write_settings(conn: &Connection, settings: &BookSettings) -> Result<(), StoreError> {
    DocumentContent::check_rate(settings.vat_rate)?;
    let accounts = [
        settings.receivable_account,
        settings.vat_account,
        settings.income_account,
    ];
    for code in accounts.into_iter().flatten() {
        journal::require_account(conn, code)?;
    }
    conn.execute(
        "UPDATE book_settings SET vat_rate = ?1, receivable_account = ?2, \
         vat_account = ?3, income_account = ?4",
        params![
            settings.vat_rate,
            settings.receivable_account,
            settings.vat_account,
            settings.income_account,
        ],
    )?;
    Ok(())
}

/// The next number of the type, or the number written in the pad.
fn take_number(
    conn: &Connection,
    kind: DocumentKind,
    pad_number: Option<u32>,
) -> Result<u32, StoreError> {
    let Some(number) = pad_number else {
        return Ok(conn.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            [kind.code()],
            |row| row.get(0),
        )?);
    };
    let taken: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM document WHERE kind = ?1 AND number = ?2)",
        params![kind.code(), number],
        |row| row.get(0),
    )?;
    if taken {
        return Err(DocumentError::PadNumberTaken(number).into());
    }
    conn.execute(
        "INSERT INTO document_counter (kind, last) VALUES (?1, ?2) \
         ON CONFLICT (kind) DO UPDATE SET last = MAX(last, ?2)",
        params![kind.code(), number],
    )?;
    Ok(number)
}

fn link(conn: &Connection, id: i64, source: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE document SET source_id = ?1 WHERE id = ?2",
        params![source, id],
    )?;
    Ok(())
}

/// Posts the journal entry of an accounting document.
fn record(
    conn: &Connection,
    content: &DocumentContent,
    number: u32,
    totals: DocumentTotals,
    outside_vat: bool,
) -> Result<(), StoreError> {
    let settings = read_settings(conn)?;
    let receivable = customer::read_account(conn, content.customer)?
        .or(settings.receivable_account)
        .ok_or(DocumentError::MissingSetting("חשבון לקוחות"))?;
    let income = content
        .lines
        .iter()
        .map(|line| {
            let mut account = income_account(conn, line, &settings)?;
            if outside_vat {
                account = zero_vat_account(conn, account)?;
            }
            Ok(((account, line.project), line.total()?))
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    let entry = JournalEntry {
        date: content.date,
        reference: content.kind.label().to_owned(),
        number,
        description: format!("{} {number}", content.kind.label()),
        status: EntryStatus::Open,
        lines: posting(totals, receivable, settings.vat_account, &income)?,
    };
    entry.validate()?;
    require_free(conn, &entry)?;
    journal::insert(conn, &entry)?;
    Ok(())
}

/// A document never takes over an entry that was posted by hand under its number.
pub(crate) fn require_free(conn: &Connection, entry: &JournalEntry) -> Result<(), StoreError> {
    let taken: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM journal_entry WHERE reference = ?1 AND number = ?2)",
        params![entry.reference, entry.number],
        |row| row.get(0),
    )?;
    if taken {
        return Err(StoreError::EntryConflict {
            reference: entry.reference.clone(),
            number: entry.number,
        });
    }
    Ok(())
}

/// The income account of the line's sort code, or the book's default one.
pub(crate) fn income_account(
    conn: &Connection,
    line: &DocumentLine,
    settings: &BookSettings,
) -> Result<u32, StoreError> {
    let Some(sort_code) = line.sort_code else {
        return Ok(settings
            .income_account
            .ok_or(DocumentError::MissingSetting("חשבון הכנסות"))?);
    };
    let code = conn
        .query_row(
            "SELECT code FROM account WHERE type = 'income' AND sort_code = ?1 \
             ORDER BY code LIMIT 1",
            [sort_code],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code.ok_or(DocumentError::NoIncomeAccount(sort_code))?)
}

/// `account` itself unless its sort code is one of taxed sales, and then the first income
/// account of exempt or zero rated sales.
pub(crate) fn zero_vat_account(conn: &Connection, account: u32) -> Result<u32, StoreError> {
    let taxed: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM account a JOIN sort_code s ON s.code = a.sort_code \
         WHERE a.code = ?1 AND s.vat_class = ?2 AND s.vat_rate > 0)",
        params![account, VatClass::TaxableSales.code()],
        |row| row.get(0),
    )?;
    if !taxed {
        return Ok(account);
    }
    let code = conn
        .query_row(
            "SELECT a.code FROM account a JOIN sort_code s ON s.code = a.sort_code \
             WHERE a.type = 'income' AND (s.vat_class = ?1 OR (s.vat_class = ?2 AND s.vat_rate = 0)) \
             ORDER BY a.code LIMIT 1",
            params![
                VatClass::ExemptSales.code(),
                VatClass::TaxableSales.code()
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code.ok_or(DocumentError::NoZeroVatAccount(account))?)
}

pub(crate) fn read_settings(conn: &Connection) -> Result<BookSettings, StoreError> {
    let settings = conn.query_row(
        "SELECT vat_rate, receivable_account, vat_account, income_account FROM book_settings",
        [],
        |row| {
            Ok(BookSettings {
                vat_rate: row.get(0)?,
                receivable_account: row.get(1)?,
                vat_account: row.get(2)?,
                income_account: row.get(3)?,
            })
        },
    )?;
    Ok(settings)
}

fn require_draft(conn: &Connection, id: i64) -> Result<(), StoreError> {
    let number: Option<u32> = conn
        .query_row("SELECT number FROM document WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .ok_or(StoreError::DocumentNotFound(id))?;
    match number {
        Some(_) => Err(DocumentError::Issued.into()),
        None => Ok(()),
    }
}

fn insert_lines(conn: &Connection, id: i64, lines: &[DocumentLine]) -> Result<(), StoreError> {
    for (line_no, line) in (1_i64..).zip(lines) {
        if let Some(code) = line.project {
            project::require(conn, code)?;
        }
        conn.execute(
            "INSERT INTO document_line (document_id, line_no, description, quantity, \
             unit_price, sort_code, total, item, project) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                line_no,
                line.description.trim(),
                line.quantity,
                line.unit_price,
                line.sort_code,
                line.total()?,
                line.item,
                line.project,
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_document(conn: &Connection, id: i64) -> Result<Document, StoreError> {
    let mut document = conn
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], from_row)
        .optional()?
        .ok_or(StoreError::DocumentNotFound(id))?;
    let mut statement = conn.prepare_cached(
        "SELECT description, quantity, unit_price, sort_code, item, project FROM document_line \
         WHERE document_id = ?1 ORDER BY line_no",
    )?;
    let lines = statement.query_map([id], |row| {
        Ok(DocumentLine {
            description: row.get(0)?,
            quantity: row.get(1)?,
            unit_price: row.get(2)?,
            sort_code: row.get(3)?,
            item: row.get(4)?,
            project: row.get(5)?,
        })
    })?;
    document.content.lines = lines.collect::<Result<_, _>>()?;
    Ok(document)
}

/// The document without its lines, which are read separately.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Document> {
    let conversion = |column, err: Box<dyn std::error::Error + Send + Sync>| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, err)
    };
    let linked = |column| -> rusqlite::Result<Option<(DocumentKind, u32)>> {
        let kind: Option<String> = row.get(column)?;
        let Some(kind) = kind else {
            return Ok(None);
        };
        let kind = kind
            .parse()
            .map_err(|err: DocumentError| conversion(column, err.into()))?;
        Ok(Some((kind, row.get(column + 1)?)))
    };
    Ok(Document {
        posted: row.get(12)?,
        cancelled_on: row
            .get::<_, Option<String>>(17)?
            .map(|text| parse_date(&text))
            .transpose()
            .map_err(|err| conversion(17, err.into()))?,
        historical: row.get(18)?,
        source: linked(13)?,
        converted_to: linked(15)?,
        id: row.get(0)?,
        number: row.get(2)?,
        vat_rate: row.get(6)?,
        credited: row.get(11)?,
        totals: DocumentTotals {
            subtotal: row.get(7)?,
            vat: row.get(8)?,
            total: row.get(9)?,
        },
        content: DocumentContent {
            kind: row
                .get::<_, String>(1)?
                .parse()
                .map_err(|err: DocumentError| conversion(1, err.into()))?,
            date: parse_date(&row.get::<_, String>(3)?).map_err(|err| conversion(3, err.into()))?,
            due: row
                .get::<_, Option<String>>(10)?
                .map(|text| parse_date(&text))
                .transpose()
                .map_err(|err| conversion(10, err.into()))?,
            customer: row.get(4)?,
            notes: row.get(5)?,
            lines: Vec::new(),
        },
    })
}
