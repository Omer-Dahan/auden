//! Repository for the sort codes of a book.

use auden_core::vat::{SortCode, VatAccounts};
use rusqlite::params;
use rusqlite::types::Type;

use crate::user::SETTINGS_ACTION;
use crate::{BookDb, StoreError};

impl BookDb {
    /// The accounts that documents and expense invoices record VAT on.
    pub fn vat_accounts(&self) -> Result<VatAccounts, StoreError> {
        Ok(VatAccounts {
            output: self.settings()?.vat_account,
            input: self.expense_accounts()?.input_vat,
        })
    }

    /// Defines a sort code. Its number must not be taken.
    pub fn add_sort_code(&self, sort_code: &SortCode) -> Result<(), StoreError> {
        sort_code.validate()?;
        let tx = self.write()?;
        let added = tx.execute(
            "INSERT INTO sort_code (code, name, vat_class, vat_rate) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (code) DO NOTHING",
            params![
                sort_code.code,
                sort_code.name.trim(),
                sort_code.class.code(),
                sort_code.vat_rate,
            ],
        )?;
        if added == 0 {
            return Err(StoreError::DuplicateSortCode(sort_code.code));
        }
        let subject = format!("sort code add {}", sort_code.code);
        self.audit(&tx, SETTINGS_ACTION, &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces the sort code of this number. Reports read the class and the rate from here, so
    /// once journal lines depend on them only the name may change.
    pub fn update_sort_code(&self, sort_code: &SortCode) -> Result<(), StoreError> {
        sort_code.validate()?;
        let tx = self.write()?;
        let current = self
            .list_sort_codes()?
            .into_iter()
            .find(|row| row.code == sort_code.code)
            .ok_or(StoreError::SortCodeNotFound(sort_code.code))?;
        if (current.class, current.vat_rate) != (sort_code.class, sort_code.vat_rate)
            && tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM journal_line l \
                 JOIN account a ON a.code = l.account WHERE a.sort_code = ?1)",
                [sort_code.code],
                |row| row.get(0),
            )?
        {
            return Err(StoreError::SortCodeInUse(sort_code.code));
        }
        tx.execute(
            "UPDATE sort_code SET name = ?2, vat_class = ?3, vat_rate = ?4 WHERE code = ?1",
            params![
                sort_code.code,
                sort_code.name.trim(),
                sort_code.class.code(),
                sort_code.vat_rate,
            ],
        )?;
        let subject = format!("sort code update {}", sort_code.code);
        self.audit(&tx, SETTINGS_ACTION, &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// All sort codes, ordered by number.
    pub fn list_sort_codes(&self) -> Result<Vec<SortCode>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT code, name, vat_class, vat_rate FROM sort_code ORDER BY code")?;
        let rows = statement.query_map([], |row| {
            Ok(SortCode {
                code: row.get(0)?,
                name: row.get(1)?,
                class: row.get::<_, String>(2)?.parse().map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(err))
                })?,
                vat_rate: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
