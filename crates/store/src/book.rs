//! The books of a single business, kept in a database file of their own.

use std::collections::BTreeSet;
use std::path::PathBuf;

use auden_core::business::{BusinessNumber, BusinessType, VatStatus};
use auden_core::opening::OpeningError;
use chrono::{Local, NaiveDate};
use rusqlite::{Connection, params};

use crate::identity::{Actor, Channel};
use crate::{
    BusinessDb, Migrations, StoreError, create_data_dirs, legacy, open_migrated, read_version,
    settings, upgrade,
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
    (47, include_str!("../migrations/book/0047_month_lock.sql")),
    (48, include_str!("../migrations/book/0048_card_match.sql")),
    (
        49,
        include_str!("../migrations/book/0049_donation_settings.sql"),
    ),
    (
        50,
        include_str!("../migrations/book/0050_donation_receipts.sql"),
    ),
    (
        51,
        include_str!("../migrations/book/0051_donation_report.sql"),
    ),
    (52, include_str!("../migrations/book/0052_allocation.sql")),
    (53, include_str!("../migrations/book/0053_bank_rules.sql")),
    (
        54,
        include_str!("../migrations/book/0054_cheque_due_date.sql"),
    ),
    (55, include_str!("../migrations/book/0055_bank_groups.sql")),
    (
        56,
        include_str!("../migrations/book/0056_journal_line_import_fields.sql"),
    ),
];

/// A reopening of a closed month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    /// `YYYY-MM`.
    pub month: String,
    pub reason: String,
}

/// The key of the calendar month a day is in, `YYYY-MM`.
fn month_key(day: NaiveDate) -> String {
    day.format("%Y-%m").to_string()
}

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
    pub fn single_entry(&self) -> bool {
        self.single_entry
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        read_version(&self.conn)
    }

    /// Locks the calendar month of `day`: nothing dated inside it is written, changed or
    /// removed until it is reopened.
    pub fn close_month(&self, day: NaiveDate) -> Result<(), StoreError> {
        let month = month_key(day);
        let tx = self.write()?;
        let closed = tx.execute(
            "INSERT INTO closed_month (month) VALUES (?1) ON CONFLICT (month) DO NOTHING",
            [&month],
        )?;
        if closed == 0 {
            return Err(StoreError::MonthAlreadyClosed(month));
        }
        self.audit(&tx, "month-close", &month)?;
        tx.commit()?;
        Ok(())
    }

    /// Opens a closed month for writing again and records who did it and why.
    pub fn reopen_month(&self, day: NaiveDate, user: &str, reason: &str) -> Result<(), StoreError> {
        let (user, reason) = (user.trim(), reason.trim());
        if user.is_empty() {
            return Err(OpeningError::EmptyUser.into());
        }
        if reason.is_empty() {
            return Err(StoreError::EmptyMonthReason);
        }
        let month = month_key(day);
        let tx = self.write()?;
        if tx.execute("DELETE FROM closed_month WHERE month = ?1", [&month])? == 0 {
            return Err(StoreError::MonthNotClosed(month));
        }
        tx.execute(
            "INSERT INTO month_audit (at, user, month, reason, os_user, channel) \
             VALUES (?1, ?2, ?3, ?4, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
            params![Local::now().to_rfc3339(), user, month, reason],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The closed months, as `YYYY-MM`.
    pub fn closed_months(&self) -> Result<BTreeSet<String>, StoreError> {
        let mut statement = self.conn.prepare("SELECT month FROM closed_month")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Oldest first.
    pub fn month_audit_log(&self) -> Result<Vec<MonthAuditRow>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT at, user, month, reason FROM month_audit ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(MonthAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                month: row.get(2)?,
                reason: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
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
        self.open_book_for(number, Actor::current())
    }

    /// `open_book` for a connection whose audit rows name `channel` instead of the program's.
    pub fn open_book_as(
        &self,
        number: &BusinessNumber,
        channel: Channel,
    ) -> Result<BookDb, StoreError> {
        self.open_book_for(number, Actor::through(Some(channel)))
    }

    fn open_book_for(&self, number: &BusinessNumber, actor: Actor) -> Result<BookDb, StoreError> {
        let path = self.book_path(number)?;
        if let Some(dir) = path.parent() {
            create_data_dirs(dir)?;
        }
        let business = self.find_business(number)?;
        let backups = upgrade::backups_dir(&self.path);
        let mut backed_up = None;
        let opened = open_migrated(&path, MIGRATIONS, |version| {
            let file = upgrade::back_up_book(&path, &backups, &business, version)?;
            backed_up = Some(file);
            Ok(())
        });
        if let Some(file) = &backed_up {
            upgrade::log(&self.conn, Some(number.as_str()), "upgrade", Ok(file));
        }
        if let Err(error @ StoreError::UpgradeBackup { .. }) = &opened {
            upgrade::log(&self.conn, Some(number.as_str()), "upgrade", Err(error));
        }
        let conn = opened?;
        settings::copy_header(&conn, &business)?;
        actor.attach(&conn)?;
        Ok(BookDb {
            conn,
            vat_exempt: business.vat_status == VatStatus::Exempt,
            single_entry: business.kind != BusinessType::Company,
            actor: actor.name().to_owned(),
        })
    }
}
