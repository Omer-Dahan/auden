//! Repository for the single-entry cash book of a business.

use auden_core::cash_book::CashRow;
use auden_core::journal::parse_date;
use rusqlite::types::Type;
use rusqlite::{Row, params};

use crate::{BookDb, StoreError};

impl BookDb {
    /// Validates and stores a row, returning its id.
    pub fn add_cash_row(&self, row: &CashRow) -> Result<i64, StoreError> {
        row.validate()?;
        self.connection().execute(
            "INSERT INTO cash_row (date, description, kind, amount, vat_rate, vat_amount, \
             withholding, reference) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.date.to_string(),
                row.description.trim(),
                row.kind.code(),
                row.amount,
                row.vat_rate,
                row.vat_amount,
                row.withholding,
                row.reference.trim(),
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    /// The rows of one year, oldest first.
    pub fn list_cash_rows(&self, year: i32) -> Result<Vec<CashRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT date, description, kind, amount, vat_rate, vat_amount, withholding, \
             reference FROM cash_row WHERE year = ?1 ORDER BY date, id",
        )?;
        let rows = statement.query_map([year], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<CashRow> {
    let conversion = |column, err: Box<dyn std::error::Error + Send + Sync>| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, err)
    };
    Ok(CashRow {
        date: parse_date(&row.get::<_, String>(0)?).map_err(|err| conversion(0, err.into()))?,
        description: row.get(1)?,
        kind: row
            .get::<_, String>(2)?
            .parse()
            .map_err(|err: auden_core::cash_book::CashError| conversion(2, err.into()))?,
        amount: row.get(3)?,
        vat_rate: row.get(4)?,
        vat_amount: row.get(5)?,
        withholding: row.get(6)?,
        reference: row.get(7)?,
    })
}
