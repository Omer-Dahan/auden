//! Repository for receipts and document closing (סגירת מסמכים). Money of a receipt that closes
//! no document stays as credit of the customer.

use auden_core::aging::{CustomerCredit, OpenEntry, OpenItem};
use auden_core::customer::CardKind;
use auden_core::document::{DocumentError, DocumentKind};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, parse_date};
use auden_core::money::format_agorot;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent, ReceiptError, posting};
use chrono::{Datelike, NaiveDate};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::document::{self, Document};
use crate::{
    AdminError, BookDb, CodeList, Posted, StoreError, customer, journal, register, withholding,
};

/// The receipt counter shares the table of the document counters.
const COUNTER: &str = "receipt";

/// The journal reference of a receipt, which with its number identifies the entry.
pub(crate) const REFERENCE: &str = "קבלה";

/// Donation receipts are a series of their own. It starts high, so that a receipt number alone
/// still identifies a receipt.
pub const FIRST_DONATION_NUMBER: u32 = 5_000_001;

const DONATION_COUNTER: &str = "donation";

const ANONYMOUS_DONOR: &str = "תרומה בעילום שם";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DonationError {
    #[error("אין אישור סעיף 46 בתוקף בתאריך הקבלה ({0}). אפשר להפיק תרומה ללא סעיף 46")]
    NoApproval(String),
    #[error("סוג קבלה {0} אינו סוג של תרומות")]
    NotADonationType(u32),
    #[error("לתורם אין תרומות בשנת המס {0}")]
    NothingDonated(i32),
    #[error("סוג קבלה של תרומות מופק רק כקבלת תרומה")]
    OwnPath,
    #[error("קבלת תרומה לא סוגרת מסמכים")]
    Closing,
    #[error("בכרטיס התורם אין מספר זהות או תאגיד")]
    MissingDonorId,
    #[error("קבלה {0} היא קבלת תרומה, אי אפשר להפיק ממנה חשבונית או לסגור בה מסמכים")]
    NotACustomerPayment(u32),
    #[error("השינוי מעביר את תרומה {0} לשנת מס אחרת. יש לבטל את הקבלה ולהפיק חדשה")]
    OtherTaxYear(u32),
    #[error("מספר {0} שמור לסדרת התרומות, אי אפשר לקלוט אותו כקבלה רגילה")]
    ReservedNumber(u32),
    #[error("ההעתקה מפצלת את התרומה לכמה קבלות, יש להפיק אותן כתרומה חדשה")]
    SplitCopy,
    #[error("קבלה {0} אינה ממתינה למספר דיווח")]
    NotAwaitingReport(u32),
    #[error("חובה להזין מספר דיווח")]
    EmptyReportNumber,
    #[error("מספר הדיווח {0} כבר רשום")]
    ReportNumberTaken(String),
    #[error("אי אפשר להדפיס מקור של קבלה {0} לפני שהוזן מספר הדיווח. אפשר להדפיס טיוטה")]
    OriginalUnreported(u32),
}

/// How the donor is identified on the receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DonorIdentity {
    Person,
    Company,
    Foreign,
    NoId,
    Anonymous,
}

impl DonorIdentity {
    const ALL: [Self; 5] = [
        Self::Person,
        Self::Company,
        Self::Foreign,
        Self::NoId,
        Self::Anonymous,
    ];

    /// Stable code used in storage.
    pub fn code(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Company => "company",
            Self::Foreign => "foreign",
            Self::NoId => "none",
            Self::Anonymous => "anonymous",
        }
    }
}

/// A donation as it was received, which may take several receipts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DonationContent {
    pub receipt: ReceiptContent,
    /// A receipt type marked as a donation, with a section 46 approval or without.
    pub receipt_type: u32,
    /// `None` is a person when the card has an ID number, and a donor without one otherwise.
    pub identity: Option<DonorIdentity>,
    pub purpose: String,
}

/// What a donation receipt froze when it was issued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DonationRecord {
    pub donor_name: String,
    pub identity: DonorIdentity,
    pub id_number: Option<String>,
    pub approved: bool,
    pub purpose: String,
    pub restored: bool,
}

/// A donation receipt, or the cancellation document of one, that waits for a report number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReport {
    pub receipt_number: u32,
    /// The date of the receipt, or of its cancellation.
    pub date: NaiveDate,
    pub total: i64,
    /// For a cancellation document, the report number of the receipt it cancels.
    pub cancels: Option<String>,
}

/// The tax year a payment of a donation belongs to: that of the day it was received, or the
/// later year a cheque falls due in.
pub(crate) fn tax_year(date: NaiveDate, method: PaymentMethod) -> i32 {
    match method {
        PaymentMethod::Cheque(cheque) => cheque.due.year().max(date.year()),
        _ => date.year(),
    }
}

/// The payments of each receipt of a donation: one per payment method and tax year, in the
/// order they first appear.
fn split_donation(content: &ReceiptContent) -> Vec<ReceiptContent> {
    let mut groups: Vec<((&str, i32), ReceiptContent)> = Vec::new();
    for &payment in &content.payments {
        let key = (
            payment.method.code(),
            tax_year(content.date, payment.method),
        );
        match groups.iter_mut().find(|(other, _)| *other == key) {
            Some((_, group)) => group.payments.push(payment),
            None => groups.push((
                key,
                ReceiptContent {
                    payments: vec![payment],
                    ..content.clone()
                },
            )),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

/// The accounts that the payment methods of receipts are debited to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaymentAccounts {
    pub cash: Option<u32>,
    pub cheque: Option<u32>,
    pub bank: Option<u32>,
    pub card: Option<u32>,
}

impl PaymentAccounts {
    fn of(&self, method: PaymentMethod) -> Result<u32, DocumentError> {
        let (account, setting) = match method {
            PaymentMethod::Cash => (self.cash, "חשבון קופה"),
            PaymentMethod::Cheque(_) => (self.cheque, "חשבון צ'קים"),
            PaymentMethod::BankTransfer => (self.bank, "חשבון בנק"),
            PaymentMethod::CreditCard => (self.card, "חשבון סליקת אשראי"),
        };
        account.ok_or(DocumentError::MissingSetting(setting))
    }
}

/// Part of a receipt that closes a document, identified by its type and number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub kind: DocumentKind,
    pub number: u32,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub number: u32,
    /// What the receipt settles: its payments and the tax withheld from them.
    pub total: i64,
    /// Tax the customer withheld at the rate of their card.
    pub withheld: i64,
    /// Not yet used to close any document.
    pub unallocated: i64,
    pub cancelled_on: Option<NaiveDate>,
    pub content: ReceiptContent,
}

/// An issued document that still has money due on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDocument {
    pub kind: DocumentKind,
    pub number: u32,
    pub date: NaiveDate,
    pub total: i64,
    pub balance: i64,
}

/// A tax invoice, on paper too, and a proforma ask for money. An invoice-receipt is paid when issued.
fn is_closable(kind: DocumentKind) -> bool {
    matches!(
        kind,
        DocumentKind::TaxInvoice | DocumentKind::PadInvoice | DocumentKind::Proforma
    )
}

impl BookDb {
    pub fn payment_accounts(&self) -> Result<PaymentAccounts, StoreError> {
        read_payment_accounts(self.connection())
    }

    pub fn save_payment_accounts(&self, accounts: &PaymentAccounts) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.payments = *accounts;
        self.save_setup(&setup)
    }

    /// Posts the journal entry of a stored receipt, such as one saved before the book had a
    /// receivable account. Posting it again changes nothing.
    pub fn post_receipt(&self, number: u32) -> Result<Posted, StoreError> {
        let receipt = self.receipt(number)?;
        if receipt.cancelled_on.is_some() {
            return Err(AdminError::ReceiptCancelled(number).into());
        }
        let donated = self.donation_record(number)?.is_some_and(|d| !d.restored);
        let credit = if donated {
            self.donation_income_account()?
        } else {
            customer::read_account(self.connection(), receipt.content.customer)?
                .or(self.settings()?.receivable_account)
                .ok_or(DocumentError::MissingSetting("חשבון לקוחות"))?
        };
        let entry = receipt_entry(self.connection(), number, &receipt.content, credit)?;
        self.post_generated(&entry)
    }

    /// Stores a receipt under the next number and closes the given documents with it. The
    /// payments are the money that arrived; a card with a withholding rate adds the tax the
    /// customer kept, so the receipt settles the amount before withholding. A book
    /// with a receivable account also gets the journal entry of the receipt.
    /// Any failure stores nothing and takes no number.
    pub fn add_receipt(
        &self,
        content: &ReceiptContent,
        allocations: &[Allocation],
    ) -> Result<Receipt, StoreError> {
        self.add_typed_receipt(content, allocations, None)
    }

    /// [`Self::add_receipt`] for a receipt of one of the receipt types of the cash settings.
    pub fn add_typed_receipt(
        &self,
        content: &ReceiptContent,
        allocations: &[Allocation],
        receipt_type: Option<u32>,
    ) -> Result<Receipt, StoreError> {
        let tx = self.write()?;
        if let Some(code) = receipt_type
            && self.is_donation_type(code)?
        {
            return Err(DonationError::OwnPath.into());
        }
        let receipt = self.insert_receipt(&tx, content, allocations, receipt_type, None)?;
        tx.commit()?;
        Ok(receipt)
    }

    /// Whether receipts of this type are issued by [`Self::add_donation`].
    pub fn is_donation_type(&self, code: u32) -> Result<bool, StoreError> {
        Ok(self
            .register_codes(CodeList::ReceiptType)?
            .iter()
            .any(|row| row.code == code && (row.section46 || row.donation)))
    }

    /// Issues the receipts of a donation, one per payment method and tax year, all of them or
    /// none. They are numbered in the donation series, take no withholding, close no document
    /// and are posted to the donation income account. A section 46 type needs an approval that
    /// is valid on the receipt date.
    pub fn add_donation(&self, donation: &DonationContent) -> Result<Vec<Receipt>, StoreError> {
        let tx = self.write()?;
        let content = &donation.receipt;
        content.total()?;
        let code = donation.receipt_type;
        let kind = self
            .register_codes(CodeList::ReceiptType)?
            .into_iter()
            .find(|row| row.code == code)
            .ok_or(StoreError::CodeNotFound(
                CodeList::ReceiptType.label(),
                code,
            ))?;
        if !(kind.section46 || kind.donation) {
            return Err(DonationError::NotADonationType(code).into());
        }
        if kind.section46 {
            let status = self.institution()?.approval_on(content.date);
            if !status.is_valid() {
                return Err(DonationError::NoApproval(status.describe()).into());
            }
        }
        let card = self.find_customer(content.customer)?;
        if card.customer.kind == CardKind::Supplier {
            return Err(DocumentError::NotACustomer(card.id).into());
        }
        let tax_id = card.customer.tax_id.map(|id| id.as_str().to_owned());
        let identity = donation.identity.unwrap_or(if tax_id.is_some() {
            DonorIdentity::Person
        } else {
            DonorIdentity::NoId
        });
        let id_number = match identity {
            DonorIdentity::Person | DonorIdentity::Company => {
                Some(tax_id.ok_or(DonationError::MissingDonorId)?)
            }
            DonorIdentity::Foreign => tax_id,
            DonorIdentity::NoId | DonorIdentity::Anonymous => None,
        };
        let record = DonationRecord {
            donor_name: if identity == DonorIdentity::Anonymous {
                ANONYMOUS_DONOR.to_owned()
            } else {
                card.customer.name
            },
            identity,
            id_number,
            approved: kind.section46,
            purpose: donation.purpose.trim().to_owned(),
            restored: false,
        };
        let income = self.donation_income_account()?;
        let receipts = split_donation(content)
            .iter()
            .map(|part| self.insert_donation(&tx, part, code, &record, income))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(receipts)
    }

    /// The donation details of a receipt, if it is a donation receipt.
    pub fn donation_record(&self, number: u32) -> Result<Option<DonationRecord>, StoreError> {
        let record = self
            .connection()
            .query_row(
                "SELECT donor_name, id_kind, id_number, approved, purpose, restored \
                 FROM receipt_donation WHERE receipt_number = ?1",
                [number],
                |row| {
                    let kind: String = row.get(1)?;
                    Ok(DonationRecord {
                        donor_name: row.get(0)?,
                        // The column's CHECK allows no other value.
                        identity: DonorIdentity::ALL
                            .into_iter()
                            .find(|known| known.code() == kind)
                            .unwrap_or(DonorIdentity::NoId),
                        id_number: row.get(2)?,
                        approved: row.get(3)?,
                        purpose: row.get(4)?,
                        restored: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(record)
    }

    /// Records the report number of the document of this receipt that waits for one: its
    /// cancellation document if there is one, and the receipt itself otherwise.
    pub fn set_report_number(&self, receipt: u32, report_number: &str) -> Result<(), StoreError> {
        let report_number = report_number.trim();
        if report_number.is_empty() {
            return Err(DonationError::EmptyReportNumber.into());
        }
        let tx = self.write()?;
        let pending = self
            .awaiting_report()?
            .into_iter()
            .find(|pending| pending.receipt_number == receipt)
            .ok_or(DonationError::NotAwaitingReport(receipt))?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM donation_report WHERE report_number = ?1)",
            [report_number],
            |row| row.get(0),
        )?;
        if taken {
            return Err(DonationError::ReportNumberTaken(report_number.to_owned()).into());
        }
        let cancellation = pending.cancels.is_some();
        tx.execute(
            "INSERT INTO donation_report (receipt_number, cancellation, original_number, \
             report_number) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (receipt_number, cancellation) \
             DO UPDATE SET report_number = excluded.report_number",
            params![receipt, cancellation, pending.cancels, report_number],
        )?;
        let subject = format!("{receipt}: {report_number}");
        self.audit(&tx, "donation-report", &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// The section 46 receipts and cancellation documents without a report number, by receipt
    /// number. A receipt cancelled before it was reported has nothing to report.
    pub fn awaiting_report(&self) -> Result<Vec<PendingReport>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT r.number, r.date, r.total, NULL FROM receipt r \
             JOIN receipt_donation d ON d.receipt_number = r.number WHERE d.approved = 1 \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
             AND r.number NOT IN (SELECT receipt_number FROM donation_report) \
             UNION ALL \
             SELECT r.number, x.date, r.total, p.original_number FROM donation_report p \
             JOIN receipt r ON r.number = p.receipt_number \
             JOIN receipt_cancellation x ON x.receipt_number = p.receipt_number \
             WHERE p.cancellation = 1 AND p.report_number IS NULL \
             ORDER BY 1",
        )?;
        let pending = statement
            .query_map([], |row| {
                Ok(PendingReport {
                    receipt_number: row.get(0)?,
                    date: date_at(row, 1)?,
                    total: row.get(2)?,
                    cancels: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(pending)
    }

    /// A copy of a donation receipt, issued as a new donation of the same type.
    pub(crate) fn copy_donation(
        &self,
        number: u32,
        content: ReceiptContent,
        receipt_type: u32,
    ) -> Result<Receipt, StoreError> {
        let original = self.donation_record(number)?;
        if split_donation(&content).len() > 1 {
            return Err(DonationError::SplitCopy.into());
        }
        let mut receipts = self.add_donation(&DonationContent {
            receipt: content,
            receipt_type,
            identity: original.as_ref().map(|record| record.identity),
            purpose: original.map(|record| record.purpose).unwrap_or_default(),
        })?;
        Ok(receipts.remove(0))
    }

    fn donation_income_account(&self) -> Result<u32, StoreError> {
        let account = self
            .institution()?
            .donation_income_account
            .ok_or(DocumentError::MissingSetting("חשבון הכנסות מתרומות"))?;
        Ok(account)
    }

    fn insert_donation(
        &self,
        tx: &Connection,
        content: &ReceiptContent,
        receipt_type: u32,
        record: &DonationRecord,
        income: u32,
    ) -> Result<Receipt, StoreError> {
        let total = content.total()?;
        let number: u32 = tx.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, ?2) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            params![DONATION_COUNTER, FIRST_DONATION_NUMBER],
            |row| row.get(0),
        )?;
        insert_header(tx, number, content, total)?;
        register::set_receipt_type(tx, number, receipt_type)?;
        tx.execute(
            "INSERT INTO receipt_donation (receipt_number, donor_name, id_kind, id_number, \
             approved, purpose, issued_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                number,
                record.donor_name,
                record.identity.code(),
                record.id_number,
                record.approved,
                record.purpose,
                chrono::Local::now().to_rfc3339(),
            ],
        )?;
        let entry = receipt_entry(tx, number, content, income)?;
        entry.validate()?;
        document::require_free(tx, &entry)?;
        journal::insert(tx, &entry)?;
        let subject = format!("{number} {} {}", content.date, format_agorot(total));
        self.audit(tx, "receipt-add", &subject)?;
        read_receipt(tx, number)
    }

    /// Stores a receipt inside a transaction of the caller. `number` is given to a receipt
    /// that already has one from another program, and moves the counter past it.
    pub(crate) fn insert_receipt(
        &self,
        tx: &Connection,
        content: &ReceiptContent,
        allocations: &[Allocation],
        receipt_type: Option<u32>,
        number: Option<u32>,
    ) -> Result<Receipt, StoreError> {
        let net = content.total()?;
        let card = self.find_customer(content.customer)?;
        if card.customer.kind == CardKind::Supplier {
            return Err(DocumentError::NotACustomer(card.id).into());
        }
        let expected = allocations
            .iter()
            .fold(0_i64, |sum, a| sum.saturating_add(a.amount));
        let total = card
            .customer
            .withholding
            .gross_of(net, expected)
            .ok_or(ReceiptError::FullWithholding)?;
        let number: u32 = match number {
            Some(number) if number >= FIRST_DONATION_NUMBER => {
                return Err(DonationError::ReservedNumber(number).into());
            }
            Some(number) => {
                tx.execute(
                    "INSERT INTO document_counter (kind, last) VALUES (?1, ?2) \
                     ON CONFLICT (kind) DO UPDATE SET last = MAX(last, ?2)",
                    params![COUNTER, number],
                )?;
                number
            }
            None => tx.query_row(
                "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
                 ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
                [COUNTER],
                |row| row.get(0),
            )?,
        };
        insert_header(tx, number, content, total)?;
        if total > net {
            tx.execute(
                "INSERT INTO receipt_withholding (receipt_number, amount) VALUES (?1, ?2)",
                params![number, total - net],
            )?;
        }
        if let Some(code) = receipt_type {
            register::set_receipt_type(tx, number, code)?;
        }
        for allocation in allocations {
            self.allocate(tx, number, allocation)?;
        }
        // Without a receivable account the book has no journal side for its customers.
        let receivable = match customer::read_account(tx, content.customer)? {
            Some(own) => Some(own),
            None => document::read_settings(tx)?.receivable_account,
        };
        if let Some(receivable) = receivable {
            let entry = receipt_entry(tx, number, content, receivable)?;
            entry.validate()?;
            document::require_free(tx, &entry)?;
            journal::insert(tx, &entry)?;
        }
        let subject = format!("{number} {} {}", content.date, format_agorot(total));
        self.audit(tx, "receipt-add", &subject)?;
        let receipt = read_receipt(tx, number)?;
        Ok(receipt)
    }

    /// Uses the credit left on a receipt to close more documents, all of them or none.
    pub fn close_documents(
        &self,
        receipt: u32,
        allocations: &[Allocation],
    ) -> Result<Receipt, StoreError> {
        let tx = self.write()?;
        for allocation in allocations {
            self.allocate(&tx, receipt, allocation)?;
            let subject = format!(
                "{receipt}: {} {} {}",
                allocation.kind.code(),
                allocation.number,
                format_agorot(allocation.amount),
            );
            self.audit(&tx, "receipt-close", &subject)?;
        }
        let receipt = read_receipt(&tx, receipt)?;
        tx.commit()?;
        Ok(receipt)
    }

    pub fn receipt(&self, number: u32) -> Result<Receipt, StoreError> {
        read_receipt(self.connection(), number)
    }

    /// Receipts dated within the period, both ends included, by number.
    pub fn list_receipts(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Receipt>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self
            .connection()
            .prepare("SELECT number FROM receipt WHERE date BETWEEN ?1 AND ?2 ORDER BY number")?;
        let numbers = statement
            .query_map(params![from.to_string(), to.to_string()], |row| row.get(0))?
            .collect::<Result<Vec<u32>, _>>()?;
        numbers.into_iter().map(|n| self.receipt(n)).collect()
    }

    /// The customer's documents with money still due, oldest first.
    pub fn open_documents(&self, customer: i64) -> Result<Vec<OpenDocument>, StoreError> {
        self.find_customer(customer)?;
        let mut statement = self.connection().prepare(
            "SELECT kind, number, date, total, total - COALESCE((SELECT SUM(amount) \
             FROM document_closing WHERE document_id = document.id), 0) - COALESCE((SELECT \
             SUM(amount) FROM credit_note WHERE document_id = document.id), 0) AS balance \
             FROM document WHERE customer = ?1 AND number IS NOT NULL AND balance > 0 \
             AND id NOT IN (SELECT document_id FROM document_cancellation) \
             ORDER BY date, kind, number",
        )?;
        let documents = statement
            .query_map([customer], open_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(documents
            .into_iter()
            .filter(|document| is_closable(document.kind))
            .collect())
    }

    /// What is still due on every issued document, of one customer or of all of them. With
    /// `as_of`, only documents and receipts dated up to it count. Without it, everything does.
    pub fn open_items(
        &self,
        customer: Option<i64>,
        as_of: Option<NaiveDate>,
    ) -> Result<Vec<OpenItem>, StoreError> {
        let entries = self.open_entries(customer, as_of)?;
        Ok(entries.into_iter().map(|entry| entry.item).collect())
    }

    /// The documents behind [`Self::open_items`], oldest first.
    pub fn open_entries(
        &self,
        customer: Option<i64>,
        as_of: Option<NaiveDate>,
    ) -> Result<Vec<OpenEntry>, StoreError> {
        if let Some(customer) = customer {
            self.find_customer(customer)?;
        }
        let mut statement = self.connection().prepare(
            "SELECT kind, customer, date, due_date, payment_days, \
             total - paid - credited AS balance, number, total, paid, credited FROM (\
             SELECT d.id, d.kind, d.customer, d.date, d.due_date, d.number, d.total, \
             c.payment_days, COALESCE((SELECT SUM(amount) FROM document_closing \
             WHERE document_id = d.id AND (?2 IS NULL OR date <= ?2)), 0) AS paid, \
             COALESCE((SELECT SUM(amount) FROM credit_note WHERE document_id = d.id \
             AND (?2 IS NULL OR date <= ?2)), 0) AS credited \
             FROM document d JOIN customer c ON c.id = d.customer \
             WHERE d.number IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM document_cancellation x \
             WHERE x.document_id = d.id AND (?2 IS NULL OR x.date <= ?2)) \
             AND (?1 IS NULL OR d.customer = ?1) AND (?2 IS NULL OR d.date <= ?2)) \
             WHERE balance > 0 ORDER BY date, id",
        )?;
        let as_of = as_of.map(|date| date.to_string());
        let rows = statement.query_map(params![customer, as_of], |row| {
            let kind: DocumentKind = row
                .get::<_, String>(0)?
                .parse()
                .map_err(|err: DocumentError| conversion(0, err))?;
            let due = match row.get::<_, Option<String>>(3)? {
                Some(_) => Some(date_at(row, 3)?),
                None => None,
            };
            let item = OpenItem {
                customer: row.get(1)?,
                date: date_at(row, 2)?,
                due,
                payment_days: row.get(4)?,
                balance: row.get(5)?,
            };
            Ok(OpenEntry {
                kind,
                number: row.get(6)?,
                total: row.get(7)?,
                paid: row.get(8)?,
                credited: row.get(9)?,
                item,
            })
        })?;
        let rows = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter(|entry| is_closable(entry.kind))
            .collect())
    }

    /// Money received from the customer that closes no document: what receipts have not
    /// allocated, and what was paid on a document and credited afterwards.
    pub fn customer_credit(&self, customer: i64) -> Result<i64, StoreError> {
        let credits = self.credits(Some(customer), None)?;
        Ok(credits.first().map_or(0, |credit| credit.amount))
    }

    /// The credit of one customer or of all of them, by card number, for those who have any.
    /// `as_of` counts as in [`Self::open_items`]: money that closes a document dated after it
    /// is still credit on that date.
    pub fn credits(
        &self,
        customer: Option<i64>,
        as_of: Option<NaiveDate>,
    ) -> Result<Vec<CustomerCredit>, StoreError> {
        if let Some(customer) = customer {
            self.find_customer(customer)?;
        }
        let mut statement = self.connection().prepare(
            "SELECT customer, SUM(amount) AS credit FROM (\
             SELECT r.customer, r.total - COALESCE((SELECT SUM(rc.amount) \
             FROM receipt_closing rc JOIN document d ON d.id = rc.document_id \
             WHERE rc.receipt_number = r.number AND (?2 IS NULL OR d.date <= ?2)), 0) AS amount \
             FROM receipt r WHERE (?2 IS NULL OR r.date <= ?2) \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_donation) \
             AND NOT EXISTS (SELECT 1 FROM receipt_cancellation x \
             WHERE x.receipt_number = r.number AND (?2 IS NULL OR x.date <= ?2)) \
             UNION ALL \
             SELECT customer, MAX(0, MAX(0, MIN(closed, closed + credited - total)) - used) FROM \
             (SELECT d.customer, d.total, COALESCE((SELECT SUM(amount) FROM document_closing \
             WHERE document_id = d.id AND (?2 IS NULL OR date <= ?2)), 0) AS closed, \
             COALESCE((SELECT SUM(cc.amount) FROM credit_closing cc \
             JOIN credit_note n ON n.number = cc.credit_number \
             JOIN document t ON t.id = cc.document_id WHERE n.document_id = d.id \
             AND (?2 IS NULL OR (n.date <= ?2 AND t.date <= ?2))), 0) AS used, \
             COALESCE((SELECT SUM(amount) FROM credit_note WHERE document_id = d.id \
             AND (?2 IS NULL OR date <= ?2)), 0) AS credited \
             FROM document d WHERE d.number IS NOT NULL AND (?2 IS NULL OR d.date <= ?2))) \
             WHERE ?1 IS NULL OR customer = ?1 \
             GROUP BY customer HAVING credit > 0 ORDER BY customer",
        )?;
        let as_of = as_of.map(|date| date.to_string());
        let credits = statement
            .query_map(params![customer, as_of], |row| {
                Ok(CustomerCredit {
                    customer: row.get(0)?,
                    amount: row.get(1)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(credits)
    }

    /// The document an allocation closes, if it can be closed at all.
    pub(crate) fn closable_target(&self, allocation: &Allocation) -> Result<Document, StoreError> {
        let &Allocation {
            kind,
            number,
            amount,
        } = allocation;
        if amount <= 0 {
            return Err(ReceiptError::NotPositive.into());
        }
        if !is_closable(kind) {
            return Err(ReceiptError::NotClosable(kind.label()).into());
        }
        let document = self.find_document(kind, number)?;
        if document.cancelled_on.is_some() {
            return Err(AdminError::Cancelled.into());
        }
        Ok(document)
    }

    pub(crate) fn allocate(
        &self,
        conn: &Connection,
        receipt: u32,
        allocation: &Allocation,
    ) -> Result<(), StoreError> {
        if is_donation(conn, receipt)? {
            return Err(DonationError::NotACustomerPayment(receipt).into());
        }
        let document = self.closable_target(allocation)?;
        let &Allocation {
            kind,
            number,
            amount,
        } = allocation;
        let receipt = read_receipt(conn, receipt)?;
        if receipt.cancelled_on.is_some() {
            return Err(AdminError::ReceiptCancelled(receipt.number).into());
        }
        if document.content.customer != receipt.content.customer {
            return Err(ReceiptError::OtherCustomer(kind.label(), number).into());
        }
        if amount > receipt.unallocated {
            return Err(ReceiptError::ExceedsReceipt {
                amount: format_agorot(amount),
                available: format_agorot(receipt.unallocated),
            }
            .into());
        }
        require_balance(conn, &document, amount)?;
        conn.execute(
            "INSERT INTO receipt_closing (receipt_number, document_id, amount) \
             VALUES (?1, ?2, ?3)",
            params![receipt.number, document.id, amount],
        )?;
        Ok(())
    }
}

/// Refuses to close more than what is still due on the document.
pub(crate) fn require_balance(
    conn: &Connection,
    document: &Document,
    amount: i64,
) -> Result<(), StoreError> {
    let closed: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount), 0) FROM document_closing WHERE document_id = ?1",
        [document.id],
        |row| row.get(0),
    )?;
    let balance = (document.totals.total - closed - document.credited).max(0);
    if amount > balance {
        return Err(ReceiptError::ExceedsBalance {
            amount: format_agorot(amount),
            balance: format_agorot(balance),
        }
        .into());
    }
    Ok(())
}

fn read_payment_accounts(conn: &Connection) -> Result<PaymentAccounts, StoreError> {
    let accounts = conn.query_row(
        "SELECT cash_account, cheque_account, bank_account, card_account FROM book_settings",
        [],
        |row| {
            Ok(PaymentAccounts {
                cash: row.get(0)?,
                cheque: row.get(1)?,
                bank: row.get(2)?,
                card: row.get(3)?,
            })
        },
    )?;
    Ok(accounts)
}

pub(crate) fn write_payment_accounts(
    conn: &Connection,
    accounts: &PaymentAccounts,
) -> Result<(), StoreError> {
    let codes = [accounts.cash, accounts.cheque, accounts.bank, accounts.card];
    for code in codes.into_iter().flatten() {
        journal::require_account(conn, code)?;
    }
    conn.execute(
        "UPDATE book_settings SET cash_account = ?1, cheque_account = ?2, \
         bank_account = ?3, card_account = ?4",
        params![codes[0], codes[1], codes[2], codes[3]],
    )?;
    Ok(())
}

pub(crate) fn receipt_entry(
    conn: &Connection,
    number: u32,
    content: &ReceiptContent,
    receivable: u32,
) -> Result<JournalEntry, StoreError> {
    let accounts = read_payment_accounts(conn)?;
    let mut payments = content
        .payments
        .iter()
        .map(|payment| Ok((accounts.of(payment.method)?, payment.amount)))
        .collect::<Result<Vec<_>, DocumentError>>()?;
    let withheld = read_withheld(conn, number)?;
    if withheld > 0 {
        let account = withholding::read_accounts(conn)?
            .receivable
            .ok_or(DocumentError::MissingSetting("חשבון ניכוי במקור מלקוחות"))?;
        payments.push((account, withheld));
    }
    Ok(JournalEntry {
        date: content.date,
        reference: REFERENCE.to_owned(),
        number,
        description: format!("{REFERENCE} {number}"),
        status: EntryStatus::Open,
        lines: posting(receivable, &payments),
    })
}

pub(crate) fn read_withheld(conn: &Connection, number: u32) -> Result<i64, StoreError> {
    let withheld = conn.query_row(
        "SELECT COALESCE(SUM(amount), 0) FROM receipt_withholding WHERE receipt_number = ?1",
        [number],
        |row| row.get(0),
    )?;
    Ok(withheld)
}

/// Opens the cancellation document of a receipt that was reported; others get none.
pub(crate) fn open_cancellation_report(conn: &Connection, number: u32) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO donation_report (receipt_number, cancellation, original_number) \
         SELECT receipt_number, 1, report_number FROM donation_report \
         WHERE receipt_number = ?1 AND cancellation = 0",
        [number],
    )?;
    Ok(())
}

pub(crate) fn is_donation(conn: &Connection, number: u32) -> Result<bool, StoreError> {
    let donation = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM receipt_donation WHERE receipt_number = ?1)",
        [number],
        |row| row.get(0),
    )?;
    Ok(donation)
}

fn insert_header(
    conn: &Connection,
    number: u32,
    content: &ReceiptContent,
    total: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO receipt (number, date, customer, notes, total) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            number,
            content.date.to_string(),
            content.customer,
            content.notes.trim(),
            total,
        ],
    )?;
    insert_payments(conn, number, &content.payments)
}

fn insert_payments(conn: &Connection, number: u32, payments: &[Payment]) -> Result<(), StoreError> {
    for (line_no, payment) in (1_i64..).zip(payments) {
        let cheque = match payment.method {
            PaymentMethod::Cheque(cheque) => Some(cheque),
            _ => None,
        };
        conn.execute(
            "INSERT INTO receipt_line (receipt_number, line_no, method, amount, bank, branch, \
             cheque_number, due_date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                number,
                line_no,
                payment.method.code(),
                payment.amount,
                cheque.map(|c| c.bank),
                cheque.map(|c| c.branch),
                // SQLite integers are signed, so a larger number fails here.
                cheque
                    .map(|c| i64::try_from(c.number))
                    .transpose()
                    .map_err(|_| ReceiptError::ChequeDetails)?,
                cheque.map(|c| c.due.to_string()),
            ],
        )?;
    }
    Ok(())
}

fn read_receipt(conn: &Connection, number: u32) -> Result<Receipt, StoreError> {
    let mut receipt = conn
        .query_row(
            "SELECT number, date, customer, notes, total, total - COALESCE((SELECT SUM(amount) \
             FROM receipt_closing WHERE receipt_number = receipt.number), 0), \
             (SELECT date FROM receipt_cancellation WHERE receipt_number = receipt.number) \
             FROM receipt WHERE number = ?1",
            [number],
            receipt_from_row,
        )
        .optional()?
        .ok_or(StoreError::ReceiptNotFound(number))?;
    receipt.withheld = read_withheld(conn, number)?;
    // A donation is nobody's credit and closes nothing.
    if is_donation(conn, number)? {
        receipt.unallocated = 0;
    }
    let mut statement = conn.prepare_cached(
        "SELECT method, amount, bank, branch, cheque_number, due_date FROM receipt_line \
         WHERE receipt_number = ?1 ORDER BY line_no",
    )?;
    receipt.content.payments = statement
        .query_map([number], payment_from_row)?
        .collect::<Result<_, _>>()?;
    Ok(receipt)
}

pub(crate) fn conversion(
    column: usize,
    err: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err))
}

fn date_at(row: &Row<'_>, column: usize) -> rusqlite::Result<NaiveDate> {
    parse_date(&row.get::<_, String>(column)?).map_err(|err| conversion(column, err))
}

/// The receipt without its payment lines, which are read separately.
fn receipt_from_row(row: &Row<'_>) -> rusqlite::Result<Receipt> {
    let cancelled_on = match row.get::<_, Option<String>>(6)? {
        Some(_) => Some(date_at(row, 6)?),
        None => None,
    };
    Ok(Receipt {
        number: row.get(0)?,
        total: row.get(4)?,
        withheld: 0,
        // Money of a cancelled receipt closes nothing and is nobody's credit.
        unallocated: if cancelled_on.is_some() {
            0
        } else {
            row.get(5)?
        },
        cancelled_on,
        content: ReceiptContent {
            date: date_at(row, 1)?,
            customer: row.get(2)?,
            notes: row.get(3)?,
            payments: Vec::new(),
        },
    })
}

fn payment_from_row(row: &Row<'_>) -> rusqlite::Result<Payment> {
    let method = match row.get::<_, String>(0)?.as_str() {
        "cash" => PaymentMethod::Cash,
        "transfer" => PaymentMethod::BankTransfer,
        "card" => PaymentMethod::CreditCard,
        // The table's CHECK allows only one other value.
        _ => PaymentMethod::Cheque(Cheque {
            bank: row.get(2)?,
            branch: row.get(3)?,
            number: row.get::<_, i64>(4)?.unsigned_abs(),
            due: date_at(row, 5)?,
        }),
    };
    Ok(Payment {
        method,
        amount: row.get(1)?,
    })
}

fn open_from_row(row: &Row<'_>) -> rusqlite::Result<OpenDocument> {
    Ok(OpenDocument {
        kind: row
            .get::<_, String>(0)?
            .parse()
            .map_err(|err: DocumentError| conversion(0, err))?,
        number: row.get(1)?,
        date: date_at(row, 2)?,
        total: row.get(3)?,
        balance: row.get(4)?,
    })
}
