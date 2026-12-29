//! Repository for the daily exchange rates of a book.

use auden_core::money::{Rate, RateError, find_currency};
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::{BookDb, StoreError};

impl BookDb {
    /// Records the rate of a currency on a date that has none yet.
    pub fn add_exchange_rate(
        &self,
        code: &str,
        date: NaiveDate,
        rate: Rate,
    ) -> Result<(), StoreError> {
        let code = find_currency(code)?.code;
        let added = self.connection().execute(
            "INSERT INTO exchange_rate (currency, date, rate) VALUES (?1, ?2, ?3) \
             ON CONFLICT (currency, date) DO NOTHING",
            params![code, date.to_string(), rate.millionths()],
        )?;
        if added == 0 {
            return Err(RateError::Duplicate { code, date }.into());
        }
        Ok(())
    }

    /// Replaces a rate that was already recorded.
    pub fn update_exchange_rate(
        &self,
        code: &str,
        date: NaiveDate,
        rate: Rate,
    ) -> Result<(), StoreError> {
        let code = find_currency(code)?.code;
        let updated = self.connection().execute(
            "UPDATE exchange_rate SET rate = ?3 WHERE currency = ?1 AND date = ?2",
            params![code, date.to_string(), rate.millionths()],
        )?;
        if updated == 0 {
            return Err(RateError::Missing { code, date }.into());
        }
        Ok(())
    }

    /// The rate recorded for exactly this date. A neighbouring date is never used instead.
    pub fn exchange_rate(&self, code: &str, date: NaiveDate) -> Result<Rate, StoreError> {
        let code = find_currency(code)?.code;
        let millionths: Option<i64> = self
            .connection()
            .query_row(
                "SELECT rate FROM exchange_rate WHERE currency = ?1 AND date = ?2",
                params![code, date.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let millionths = millionths.ok_or(RateError::Missing { code, date })?;
        Ok(Rate::from_millionths(millionths)?)
    }
}
