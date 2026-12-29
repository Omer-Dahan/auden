//! Withholding tax (ניכוי מס במקור): its accounts, and the reports of what customers withheld
//! from the business and what the business withheld from suppliers.

use auden_core::journal::JournalError;
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::{BookDb, StoreError, journal};

/// The accounts withheld tax is posted to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WithholdingAccounts {
    /// Tax customers withheld from the business, an asset.
    pub receivable: Option<u32>,
    /// Tax the business withheld from suppliers and still owes the tax authority.
    pub payable: Option<u32>,
}

/// Whose payments a withholding report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithholdingSide {
    Customers,
    Suppliers,
}

/// One card's payments with tax withheld. Amounts are in agorot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithholdingLine {
    pub card: i64,
    pub name: String,
    pub tax_id: Option<String>,
    pub payments: u32,
    /// Before withholding.
    pub gross: i64,
    pub withheld: i64,
}

// A cancelled receipt and a bounced or cancelled cheque moved no money.
const CUSTOMERS: &str = "SELECT c.id, c.name, c.tax_id, COUNT(*), SUM(r.total), SUM(w.amount) \
     FROM receipt_withholding w JOIN receipt r ON r.number = w.receipt_number \
     JOIN customer c ON c.id = r.customer \
     WHERE r.date BETWEEN ?1 AND ?2 \
     AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
     GROUP BY c.id ORDER BY c.name, c.id";

const SUPPLIERS: &str = "SELECT c.id, c.name, c.tax_id, COUNT(*), SUM(p.amount), SUM(p.withheld) \
     FROM supplier_payment p JOIN issued_cheque q ON q.id = p.cheque \
     JOIN customer c ON c.id = p.supplier \
     WHERE p.date BETWEEN ?1 AND ?2 AND p.withheld > 0 AND q.status = 'active' \
     GROUP BY c.id ORDER BY c.name, c.id";

impl BookDb {
    pub fn withholding_accounts(&self) -> Result<WithholdingAccounts, StoreError> {
        read_accounts(self.connection())
    }

    pub fn save_withholding_accounts(
        &self,
        accounts: &WithholdingAccounts,
    ) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.withholding = *accounts;
        self.save_setup(&setup)
    }

    /// Per card, the payments dated within the period, both ends included, that had tax
    /// withheld, ordered by name.
    pub fn withholding_report(
        &self,
        side: WithholdingSide,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<WithholdingLine>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let query = match side {
            WithholdingSide::Customers => CUSTOMERS,
            WithholdingSide::Suppliers => SUPPLIERS,
        };
        let mut statement = self.connection().prepare(query)?;
        let rows = statement.query_map(params![from.to_string(), to.to_string()], |row| {
            Ok(WithholdingLine {
                card: row.get(0)?,
                name: row.get(1)?,
                tax_id: row.get(2)?,
                payments: row.get(3)?,
                gross: row.get(4)?,
                withheld: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

pub(crate) fn read_accounts(conn: &Connection) -> Result<WithholdingAccounts, StoreError> {
    let accounts = conn.query_row(
        "SELECT withholding_receivable_account, withholding_payable_account FROM book_settings",
        [],
        |row| {
            Ok(WithholdingAccounts {
                receivable: row.get(0)?,
                payable: row.get(1)?,
            })
        },
    )?;
    Ok(accounts)
}

pub(crate) fn write_accounts(
    conn: &Connection,
    accounts: &WithholdingAccounts,
) -> Result<(), StoreError> {
    for code in [accounts.receivable, accounts.payable]
        .into_iter()
        .flatten()
    {
        journal::require_account(conn, code)?;
    }
    conn.execute(
        "UPDATE book_settings SET withholding_receivable_account = ?1, \
         withholding_payable_account = ?2",
        params![accounts.receivable, accounts.payable],
    )?;
    Ok(())
}
