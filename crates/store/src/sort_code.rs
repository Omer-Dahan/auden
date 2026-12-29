//! Repository for the sort codes of a book.

use auden_core::vat::SortCode;
use rusqlite::params;
use rusqlite::types::Type;

use crate::{BookDb, StoreError};

impl BookDb {
    /// Defines a sort code. Its number must not be taken.
    pub fn add_sort_code(&self, sort_code: &SortCode) -> Result<(), StoreError> {
        sort_code.validate()?;
        let added = self.connection().execute(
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
