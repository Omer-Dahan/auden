//! The books of a single business, kept in a database file of their own.

use std::path::PathBuf;

use auden_core::business::{BusinessNumber, BusinessType, VatStatus};
use rusqlite::Connection;

use crate::identity::Actor;
use crate::{
    BusinessDb, Migrations, StoreError, create_data_dirs, legacy, open_migrated, read_version,
    settings,
};

/// Migrations of a book file. This chain is independent of the registry's.
pub(crate) const MIGRATIONS: Migrations = &[
    (1, include_str!("../migrations/book/0001_init.sql")),
    (2, include_str!("../migrations/book/0002_customers.sql")),
    (3, include_str!("../migrations/book/0003_journal.sql")),
    (4, include_str!("../migrations/book/0004_cash_book.sql")),
    (5, include_str!("../migrations/book/0005_documents.sql")),
    (6, include_str!("../migrations/book/0006_receipts.sql")),
    (7, include_str!("../migrations/book/0007_due_date.sql")),
    (8, include_str!("../migrations/book/0008_sort_codes.sql")),
    (9, include_str!("../migrations/book/0009_credit_notes.sql")),
    (10, include_str!("../migrations/book/0010_book_profile.sql")),
    (
        11,
        include_str!("../migrations/book/0011_payment_accounts.sql"),
    ),
    (
        12,
        include_str!("../migrations/book/0012_opening_balances.sql"),
    ),
    (
        13,
        include_str!("../migrations/book/0013_document_types.sql"),
    ),
    (14, include_str!("../migrations/book/0014_items.sql")),
    (15, include_str!("../migrations/book/0015_line_cost.sql")),
    (16, include_str!("../migrations/book/0016_doc_admin.sql")),
    (17, include_str!("../migrations/book/0017_deposits.sql")),
    (
        18,
        include_str!("../migrations/book/0018_cash_register.sql"),
    ),
    (19, include_str!("../migrations/book/0019_cheques.sql")),
    (
        20,
        include_str!("../migrations/book/0020_cancellations.sql"),
    ),
    (
        21,
        include_str!("../migrations/book/0021_expense_invoices.sql"),
    ),
    (22, include_str!("../migrations/book/0022_bank_pages.sql")),
    (23, include_str!("../migrations/book/0023_bank_recon.sql")),
    (24, include_str!("../migrations/book/0024_users.sql")),
    (25, include_str!("../migrations/book/0025_retainers.sql")),
    (26, include_str!("../migrations/book/0026_projects.sql")),
    (
        27,
        include_str!("../migrations/book/0027_equipment_inputs.sql"),
    ),
    (
        28,
        include_str!("../migrations/book/0028_purchase_documents.sql"),
    ),
    (29, include_str!("../migrations/book/0029_edits.sql")),
    (
        30,
        include_str!("../migrations/book/0030_supplier_payments.sql"),
    ),
    (
        31,
        include_str!("../migrations/book/0031_imported_documents.sql"),
    ),
    (
        32,
        include_str!("../migrations/book/0032_exchange_rates.sql"),
    ),
    (
        33,
        include_str!("../migrations/book/0033_extra_documents.sql"),
    ),
    (
        34,
        include_str!("../migrations/book/0034_cash_settings.sql"),
    ),
    (35, include_str!("../migrations/book/0035_budget.sql")),
    (36, include_str!("../migrations/book/0036_withholding.sql")),
    (
        37,
        include_str!("../migrations/book/0037_settings_lists.sql"),
    ),
    (
        38,
        include_str!("../migrations/book/0038_currency_codes.sql"),
    ),
    (
        39,
        include_str!("../migrations/book/0039_closed_year_lock.sql"),
    ),
    (
        40,
        include_str!("../migrations/book/0040_acting_identity.sql"),
    ),
    (41, include_str!("../migrations/book/0041_home_layout.sql")),
    (42, include_str!("../migrations/book/0042_import.sql")),
    (
        43,
        include_str!("../migrations/book/0043_import_history.sql"),
    ),
    (
        44,
        include_str!("../migrations/book/0044_import_report.sql"),
    ),
    (
        45,
        include_str!("../migrations/book/0045_import_template_signature.sql"),
    ),
    (
        46,
        include_str!("../migrations/book/0046_journal_reversal.sql"),
    ),
];

/// An open, fully migrated book of one business.
#[derive(Debug)]
pub struct BookDb {
    conn: Connection,
    vat_exempt: bool,
    single_entry: bool,
    /// The operating system user, recorded in the audit rows of changes.
    pub(crate) actor: String,
}

impl BookDb {
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub(crate) fn vat_exempt(&self) -> bool {
        self.vat_exempt
    }

    /// Whether the business keeps single-entry books, as anyone but a company does.
    pub(crate) fn single_entry(&self) -> bool {
        self.single_entry
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        read_version(&self.conn)
    }
}

impl BusinessDb {
    /// Where the book of a registered business lives: `books/` next to the registry file.
    pub fn book_path(&self, number: &BusinessNumber) -> Result<PathBuf, StoreError> {
        self.find_business(number)?;
        let dir = self.path.parent().unwrap_or(&self.path).join("books");
        let path = dir.join(format!("{number}.auden.db"));
        Ok(legacy::book_path(path, number))
    }

    /// Opens the book of a registered business, creating it on first use.
    pub fn open_book(&self, number: &BusinessNumber) -> Result<BookDb, StoreError> {
        let path = self.book_path(number)?;
        if let Some(dir) = path.parent() {
            create_data_dirs(dir)?;
        }
        let business = self.find_business(number)?;
        let conn = open_migrated(&path, MIGRATIONS)?;
        settings::copy_header(&conn, &business)?;
        let actor = Actor::current();
        actor.attach(&conn)?;
        Ok(BookDb {
            conn,
            vat_exempt: business.vat_status == VatStatus::Exempt,
            single_entry: business.kind != BusinessType::Company,
            actor: actor.name().to_owned(),
        })
    }
}
