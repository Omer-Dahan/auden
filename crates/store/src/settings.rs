//! The settings of a book beyond posting: its fiscal year and the header printed on documents.

use auden_core::business::Business;
use rusqlite::{Connection, params};

use crate::{BookDb, BookSettings, StoreError};

/// The business details as printed. They start as a copy of the registry and are then the
/// book's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintHeader {
    pub name: String,
    pub number: String,
    pub address: String,
    pub phone: String,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookProfile {
    /// 1 is January.
    pub fiscal_start_month: u32,
    pub header: PrintHeader,
}

impl BookDb {
    pub fn profile(&self) -> Result<BookProfile, StoreError> {
        let profile = self.connection().query_row(
            "SELECT fiscal_start_month, print_name, print_number, print_address, print_phone, \
             print_email FROM book_settings",
            [],
            |row| {
                Ok(BookProfile {
                    fiscal_start_month: row.get(0)?,
                    header: PrintHeader {
                        name: row.get(1)?,
                        number: row.get(2)?,
                        address: row.get(3)?,
                        phone: row.get(4)?,
                        email: row.get(5)?,
                    },
                })
            },
        )?;
        Ok(profile)
    }

    /// The VAT rate to charge, in basis points. An exempt dealer charges none, whatever the
    /// book's rate is.
    pub fn vat_rate(&self) -> Result<u32, StoreError> {
        if self.vat_exempt() {
            return Ok(0);
        }
        Ok(self.settings()?.vat_rate)
    }

    pub fn save_profile(&self, profile: &BookProfile) -> Result<(), StoreError> {
        let tx = self.write()?;
        write_profile(&tx, profile)?;
        tx.commit()?;
        Ok(())
    }

    /// Stores both or, when either is rejected, neither.
    pub fn save_settings_and_profile(
        &self,
        settings: &BookSettings,
        profile: &BookProfile,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        // Runs on the same connection, so it is part of the transaction.
        self.save_settings(settings)?;
        write_profile(&tx, profile)?;
        tx.commit()?;
        Ok(())
    }
}

fn write_profile(conn: &Connection, profile: &BookProfile) -> Result<(), StoreError> {
    if !(1..=12).contains(&profile.fiscal_start_month) {
        return Err(StoreError::FiscalMonth(profile.fiscal_start_month));
    }
    let header = &profile.header;
    if header.name.trim().is_empty() {
        return Err(StoreError::EmptyPrintName);
    }
    conn.execute(
        "UPDATE book_settings SET fiscal_start_month = ?1, print_name = ?2, print_number = ?3, \
         print_address = ?4, print_phone = ?5, print_email = ?6",
        params![
            profile.fiscal_start_month,
            header.name.trim(),
            header.number.trim(),
            header.address.trim(),
            header.phone.trim(),
            header.email.trim(),
        ],
    )?;
    Ok(())
}

/// Fills the print header of a book that has none yet.
pub(crate) fn copy_header(conn: &Connection, business: &Business) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE book_settings SET print_name = ?1, print_number = ?2, print_address = ?3, \
         print_phone = ?4, print_email = ?5 WHERE print_name IS NULL",
        params![
            business.name,
            business.number.as_str(),
            business.address,
            business.phone,
            business.email,
        ],
    )?;
    Ok(())
}
