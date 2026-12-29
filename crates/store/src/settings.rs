//! The settings of a book beyond posting: its fiscal year and the header printed on documents.

use auden_core::business::Business;
use rusqlite::{Connection, params};

use crate::document::write_settings;
use crate::receipt::write_payment_accounts;
use crate::user::SETTINGS_ACTION;
use crate::{BookDb, BookSettings, PaymentAccounts, StoreError, WithholdingAccounts, withholding};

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

/// Everything the settings commands change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSetup {
    pub settings: BookSettings,
    pub profile: BookProfile,
    pub withholding: WithholdingAccounts,
    pub payments: PaymentAccounts,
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
        let mut setup = self.setup()?;
        setup.profile = profile.clone();
        self.save_setup(&setup)
    }

    /// Stores both or, when either is rejected, neither.
    pub fn save_settings_and_profile(
        &self,
        settings: &BookSettings,
        profile: &BookProfile,
    ) -> Result<(), StoreError> {
        let mut setup = self.setup()?;
        setup.settings = *settings;
        setup.profile = profile.clone();
        self.save_setup(&setup)
    }

    pub fn setup(&self) -> Result<BookSetup, StoreError> {
        Ok(BookSetup {
            settings: self.settings()?,
            profile: self.profile()?,
            withholding: self.withholding_accounts()?,
            payments: self.payment_accounts()?,
        })
    }

    /// Stores every changed part or, when any is rejected, none, with one audit row that holds
    /// the old and the new value of each changed field.
    pub fn save_setup(&self, setup: &BookSetup) -> Result<(), StoreError> {
        let tx = self.write()?;
        // Runs on the same connection, so it reads inside the transaction.
        let old = self.setup()?;
        if setup.settings != old.settings {
            write_settings(&tx, &setup.settings)?;
        }
        if setup.profile != old.profile {
            write_profile(&tx, &setup.profile)?;
        }
        if setup.withholding != old.withholding {
            withholding::write_accounts(&tx, &setup.withholding)?;
        }
        if setup.payments != old.payments {
            write_payment_accounts(&tx, &setup.payments)?;
        }
        let changes: Vec<String> = fields(&old)
            .into_iter()
            .zip(fields(&self.setup()?))
            .filter(|((_, old), (_, new))| old != new)
            .map(|((name, old), (_, new))| format!("{name}: {old:?} -> {new:?}"))
            .collect();
        if !changes.is_empty() {
            self.audit(&tx, SETTINGS_ACTION, &changes.join("; "))?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn fields(setup: &BookSetup) -> [(&'static str, String); 16] {
    let code = |account: Option<u32>| account.map_or_else(|| "-".to_owned(), |c| c.to_string());
    let BookSetup {
        settings,
        profile,
        withholding,
        payments,
    } = setup;
    let header = &profile.header;
    [
        ("vat_rate", settings.vat_rate.to_string()),
        ("receivable_account", code(settings.receivable_account)),
        ("vat_account", code(settings.vat_account)),
        ("income_account", code(settings.income_account)),
        ("fiscal_start_month", profile.fiscal_start_month.to_string()),
        ("print_name", header.name.clone()),
        ("print_number", header.number.clone()),
        ("print_address", header.address.clone()),
        ("print_phone", header.phone.clone()),
        ("print_email", header.email.clone()),
        ("withholding_receivable", code(withholding.receivable)),
        ("withholding_payable", code(withholding.payable)),
        ("cash_account", code(payments.cash)),
        ("cheque_account", code(payments.cheque)),
        ("bank_account", code(payments.bank)),
        ("card_account", code(payments.card)),
    ]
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
