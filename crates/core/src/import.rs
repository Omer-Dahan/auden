//! The intermediate model every import source produces, and its pure checks. Each row carries
//! the key it has in its source, which is what makes applying a batch twice harmless.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Debug;

use chrono::NaiveDate;

use crate::account::{Account, Side};
use crate::customer::{Customer, CustomerError};
use crate::document::{DocumentContent, DocumentKind, DocumentLine};
use crate::item::Item;
use crate::journal::JournalEntry;
use crate::project::Project;
use crate::receipt::{Payment, ReceiptContent};
use crate::vat::SortCode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<T> {
    /// Stable within the source system, not only within one file.
    pub key: String,
    pub value: T,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportBankAccount {
    pub bank: u32,
    pub branch: u32,
    pub number: u32,
    /// The bookkeeping account of this bank account.
    pub ledger: u32,
    pub nickname: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOpening {
    pub year: i32,
    pub account: u32,
    pub side: Side,
    /// In agorot.
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDocument {
    pub kind: DocumentKind,
    pub number: u32,
    pub date: NaiveDate,
    pub due: Option<NaiveDate>,
    /// Source key of the customer card.
    pub customer: String,
    pub notes: String,
    pub lines: Vec<DocumentLine>,
    /// The total with VAT the source recorded, in agorot.
    pub total: i64,
    /// Set for a document whose journal entry is imported too: it is stored as the source
    /// issued it and posts nothing. Without it, issuing posts an entry at the book's rate.
    pub history: Option<History>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    /// Reference and number of the journal entry that recorded the document.
    pub reference: String,
    pub number: u32,
    /// In basis points.
    pub vat_rate: u32,
    /// In agorot.
    pub vat: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportCustomerAccount {
    /// Source key of the customer card.
    pub customer: String,
    /// The ledger account of this customer.
    pub account: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReceipt {
    pub number: u32,
    pub date: NaiveDate,
    /// Source key of the customer card.
    pub customer: String,
    pub notes: String,
    pub payments: Vec<Payment>,
}

/// Where a batch came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    /// Names the origin system; row keys are unique within it.
    pub system: String,
    /// Identifies the exact input that was read, such as a digest of its files.
    pub fingerprint: String,
}

/// The decisions of the user on how the source maps into the book.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mapping {
    /// Column and value mappings of the source reader.
    pub fields: BTreeMap<String, String>,
    /// Source customer keys that are existing cards of the book, by card number.
    pub cards: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportBatch {
    pub source: Source,
    pub sort_codes: Vec<Row<SortCode>>,
    pub accounts: Vec<Row<Account>>,
    pub projects: Vec<Row<Project>>,
    /// Customer and supplier cards.
    pub customers: Vec<Row<Customer>>,
    /// The source tells its cards apart by their keys, so two of them that look alike are
    /// still two cards. A card the book got elsewhere is matched either way.
    pub distinct_cards: bool,
    pub customer_accounts: Vec<Row<ImportCustomerAccount>>,
    pub items: Vec<Row<Item>>,
    pub bank_accounts: Vec<Row<ImportBankAccount>>,
    pub openings: Vec<Row<ImportOpening>>,
    pub entries: Vec<Row<JournalEntry>>,
    pub documents: Vec<Row<ImportDocument>>,
    pub receipts: Vec<Row<ImportReceipt>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Source,
    SortCode,
    Account,
    Project,
    Customer,
    CustomerAccount,
    Item,
    BankAccount,
    Opening,
    Entry,
    Document,
    Receipt,
}

impl Section {
    pub fn code(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::SortCode => "sort_code",
            Self::Account => "account",
            Self::Project => "project",
            Self::Customer => "customer",
            Self::CustomerAccount => "customer_account",
            Self::Item => "item",
            Self::BankAccount => "bank_account",
            Self::Opening => "opening",
            Self::Entry => "entry",
            Self::Document => "document",
            Self::Receipt => "receipt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Nothing of the batch is stored while one of these stands.
    Blocking,
    /// The key was imported before with other content, which stays.
    Difference,
    /// The book already has a record that looks like this row, so it is not added.
    Duplicate,
    /// The row is stored as it is, and the user should look at it.
    Warning,
}

impl Severity {
    pub fn code(self) -> &'static str {
        match self {
            Self::Blocking => "blocking",
            Self::Difference => "difference",
            Self::Duplicate => "duplicate",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub section: Section,
    pub key: String,
    pub severity: Severity,
    /// Hebrew, for the user.
    pub message: String,
}

/// The stored form of a row's content. Two rows are the same when these are equal.
pub trait Content {
    fn content(&self) -> String;
}

fn canonical(fields: impl Debug) -> String {
    format!("{fields:?}")
}

impl Content for SortCode {
    fn content(&self) -> String {
        canonical((self.code, self.name.trim(), self.class, self.vat_rate))
    }
}

impl Content for Account {
    fn content(&self) -> String {
        canonical((
            self.code,
            self.name.trim(),
            self.side,
            self.kind,
            self.sort_code,
            self.vat_code,
            self.report_section.trim(),
        ))
    }
}

impl Content for Project {
    fn content(&self) -> String {
        canonical((self.code, self.name.trim(), self.active))
    }
}

impl Content for Customer {
    fn content(&self) -> String {
        let card = canonical((
            self.name.trim(),
            self.kind,
            &self.tax_id,
            (&self.address, &self.city, &self.contact),
            (&self.phone, &self.email),
            self.payment_days,
            self.withholding,
            self.active,
        ));
        // Appended only when set, so that rows imported before it existed still compare equal.
        match self.vat_dealer {
            Some(dealer) => card + &canonical(dealer),
            None => card,
        }
    }
}

impl Content for ImportCustomerAccount {
    fn content(&self) -> String {
        canonical((&self.customer, self.account))
    }
}

impl Content for Item {
    fn content(&self) -> String {
        canonical((
            self.number,
            self.name.trim(),
            self.part_number.trim(),
            self.unit.trim(),
            (self.cost, self.price),
            self.vat_code,
            self.group,
            self.active,
        ))
    }
}

impl Content for ImportBankAccount {
    fn content(&self) -> String {
        canonical((
            (self.bank, self.branch, self.number),
            self.ledger,
            self.nickname.trim(),
        ))
    }
}

impl Content for ImportOpening {
    fn content(&self) -> String {
        canonical((self.year, self.account, self.side, self.amount))
    }
}

impl Content for JournalEntry {
    fn content(&self) -> String {
        let mut lines = self.lines.clone();
        lines.sort();
        canonical((
            self.date,
            self.reference.trim(),
            self.number,
            self.description.trim(),
            self.status,
            lines,
        ))
    }
}

impl Content for ImportDocument {
    fn content(&self) -> String {
        let posted = canonical((
            self.kind,
            self.number,
            self.date,
            self.due,
            &self.customer,
            self.notes.trim(),
            &self.lines,
            self.total,
        ));
        // Appended only when set, so that rows imported before it existed still compare equal.
        match &self.history {
            Some(history) => posted + &canonical(history),
            None => posted,
        }
    }
}

impl Content for ImportReceipt {
    fn content(&self) -> String {
        canonical((
            self.number,
            self.date,
            &self.customer,
            self.notes.trim(),
            &self.payments,
        ))
    }
}

impl ImportDocument {
    /// The document as the book writes it, once the customer card is known.
    pub fn to_content(&self, customer: i64) -> DocumentContent {
        DocumentContent {
            kind: self.kind,
            date: self.date,
            due: self.due,
            customer,
            notes: self.notes.clone(),
            lines: self.lines.clone(),
        }
    }
}

impl ImportReceipt {
    pub fn to_content(&self, customer: i64) -> ReceiptContent {
        ReceiptContent {
            date: self.date,
            customer,
            notes: self.notes.clone(),
            payments: self.payments.clone(),
        }
    }
}

impl ImportBatch {
    /// What is wrong with the batch on its own, before any book is looked at.
    pub fn validate(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        if self.source.system.trim().is_empty() || self.source.fingerprint.trim().is_empty() {
            issues.push(blocking(
                Section::Source,
                "",
                "חסרים שם מערכת המקור או טביעת האצבע של הקובץ".to_owned(),
            ));
        }
        check(&mut issues, Section::SortCode, &self.sort_codes, |row| {
            row.validate().map_err(|err| err.to_string())
        });
        check(&mut issues, Section::Account, &self.accounts, |row| {
            row.validate().map_err(|err| err.to_string())
        });
        check(&mut issues, Section::Project, &self.projects, |row| {
            row.validate().map_err(|err| err.to_string())
        });
        check(&mut issues, Section::Customer, &self.customers, |row| {
            if row.name.trim().is_empty() {
                return Err(CustomerError::EmptyName.to_string());
            }
            Ok(())
        });
        check(
            &mut issues,
            Section::CustomerAccount,
            &self.customer_accounts,
            |_| Ok(()),
        );
        for row in &self.customers {
            if let Some(id) = &row.value.tax_id
                && !id.has_valid_check_digit()
            {
                issues.push(Issue {
                    section: Section::Customer,
                    key: row.key.clone(),
                    severity: Severity::Warning,
                    message: CustomerError::TaxIdCheckDigit(id.as_str().to_owned()).to_string(),
                });
            }
        }
        check(&mut issues, Section::Item, &self.items, |row| {
            row.validate().map_err(|err| err.to_string())
        });
        check(
            &mut issues,
            Section::BankAccount,
            &self.bank_accounts,
            |row| {
                if row.bank == 0 || row.branch == 0 || row.number == 0 {
                    return Err("קוד בנק, סניף ומספר חשבון חייבים להיות חיוביים".to_owned());
                }
                Ok(())
            },
        );
        check(&mut issues, Section::Opening, &self.openings, |row| {
            if row.amount <= 0 {
                return Err("יתרת פתיחה חייבת להיות סכום חיובי".to_owned());
            }
            Ok(())
        });
        check(&mut issues, Section::Entry, &self.entries, |row| {
            row.validate().map_err(|err| err.to_string())
        });
        check(&mut issues, Section::Document, &self.documents, |row| {
            if row.number == 0 {
                return Err("מספר מסמך חייב להיות חיובי".to_owned());
            }
            row.to_content(0).validate().map_err(|err| err.to_string())
        });
        check(&mut issues, Section::Receipt, &self.receipts, |row| {
            if row.number == 0 {
                return Err("מספר קבלה חייב להיות חיובי".to_owned());
            }
            row.to_content(0)
                .total()
                .map(|_| ())
                .map_err(|err| err.to_string())
        });
        issues
    }
}

fn blocking(section: Section, key: &str, message: String) -> Issue {
    Issue {
        section,
        key: key.to_owned(),
        severity: Severity::Blocking,
        message,
    }
}

fn check<T>(
    issues: &mut Vec<Issue>,
    section: Section,
    rows: &[Row<T>],
    validate: impl Fn(&T) -> Result<(), String>,
) {
    let mut seen = HashSet::new();
    for row in rows {
        if row.key.trim().is_empty() {
            issues.push(blocking(section, &row.key, "חסר מפתח מקור".to_owned()));
        } else if !seen.insert(row.key.as_str()) {
            let message = "מפתח המקור מופיע יותר מפעם אחת".to_owned();
            issues.push(blocking(section, &row.key, message));
        }
        if let Err(message) = validate(&row.value) {
            issues.push(blocking(section, &row.key, message));
        }
    }
}

/// 128 bit FNV-1a. It tells whether something changed; it is not a defence against forgery.
#[derive(Debug, Clone, Copy)]
pub struct Digest(u128);

impl Default for Digest {
    fn default() -> Self {
        Self(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d)
    }
}

impl Digest {
    /// Adds one part. The length is included, so parts cannot run into each other.
    pub fn add(&mut self, part: &str) {
        for byte in (part.len() as u64)
            .to_le_bytes()
            .iter()
            .chain(part.as_bytes())
        {
            self.0 = (self.0 ^ u128::from(*byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
        }
    }

    pub fn hex(self) -> String {
        format!("{:032x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_and_empty_keys_block() {
        let project = |key: &str| Row {
            key: key.to_owned(),
            value: Project {
                code: 1,
                name: "א".to_owned(),
                active: true,
            },
        };
        let batch = ImportBatch {
            source: Source {
                system: "s".to_owned(),
                fingerprint: "f".to_owned(),
            },
            projects: vec![project("p"), project("p"), project(" ")],
            ..ImportBatch::default()
        };
        assert_eq!(batch.validate().len(), 2);
    }
}
