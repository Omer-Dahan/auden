//! Repository for the currency codes and daily exchange rates of a book.

use std::collections::BTreeMap;

use auden_core::journal::parse_date;
use auden_core::money::{CURRENCIES, Rate, RateError};
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::{BookDb, StoreError};

impl BookDb {
    /// Adds a currency code, or renames one that is already listed.
    pub fn add_currency(&self, code: &str, name: &str) -> Result<(), StoreError> {
        let code = code.trim().to_ascii_uppercase();
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(StoreError::InvalidCurrencyCode(code));
        }
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::EmptyCurrencyName);
        }
        self.connection().execute(
            "INSERT INTO currency (code, name) VALUES (?1, ?2) \
             ON CONFLICT (code) DO UPDATE SET name = excluded.name",
            params![code, name],
        )?;
        Ok(())
    }

    /// The currency codes list as `(code, name)`, ordered by code.
    pub fn currencies(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut list: BTreeMap<String, String> = CURRENCIES
            .iter()
            .map(|currency| (currency.code.to_owned(), currency.name.to_owned()))
            .collect();
        let mut statement = self
            .connection()
            .prepare("SELECT code, name FROM currency")?;
        for row in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
            let (code, name) = row?;
            list.insert(code, name);
        }
        Ok(list.into_iter().collect())
    }

    /// The listed code that matches `code` in either letter case.
    fn currency_code(&self, code: &str) -> Result<String, StoreError> {
        self.currencies()?
            .into_iter()
            .map(|(listed, _)| listed)
            .find(|listed| listed.eq_ignore_ascii_case(code.trim()))
            .ok_or_else(|| RateError::UnknownCurrency(code.to_owned()).into())
    }

    /// Recorded rates, by currency and then date. Every filter is optional and inclusive.
    pub fn exchange_rates(
        &self,
        code: Option<&str>,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Result<Vec<(String, NaiveDate, Rate)>, StoreError> {
        let code = code.map(|code| self.currency_code(code)).transpose()?;
        let mut statement = self.connection().prepare(
            "SELECT currency, date, rate FROM exchange_rate \
             WHERE (?1 IS NULL OR currency = ?1) AND (?2 IS NULL OR date >= ?2) \
             AND (?3 IS NULL OR date <= ?3) ORDER BY currency, date",
        )?;
        let rows = statement
            .query_map(
                params![
                    code,
                    from.map(|date| date.to_string()),
                    to.map(|date| date.to_string())
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(code, date, millionths)| {
                Ok((code, parse_date(&date)?, Rate::from_millionths(millionths)?))
            })
            .collect()
    }

    /// Records the rate of a currency on a date that has none yet.
    pub fn add_exchange_rate(
        &self,
        code: &str,
        date: NaiveDate,
        rate: Rate,
    ) -> Result<(), StoreError> {
        let code = self.currency_code(code)?;
        let added = self.connection().execute(
            "INSERT INTO exchange_rate (currency, date, rate) VALUES (?1, ?2, ?3) \
             ON CONFLICT (currency, date) DO NOTHING",
            params![&code, date.to_string(), rate.millionths()],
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
        let code = self.currency_code(code)?;
        let updated = self.connection().execute(
            "UPDATE exchange_rate SET rate = ?3 WHERE currency = ?1 AND date = ?2",
            params![&code, date.to_string(), rate.millionths()],
        )?;
        if updated == 0 {
            return Err(RateError::Missing { code, date }.into());
        }
        Ok(())
    }

    /// The rate recorded for exactly this date. A neighbouring date is never used instead.
    pub fn exchange_rate(&self, code: &str, date: NaiveDate) -> Result<Rate, StoreError> {
        let code = self.currency_code(code)?;
        let millionths: Option<i64> = self
            .connection()
            .query_row(
                "SELECT rate FROM exchange_rate WHERE currency = ?1 AND date = ?2",
                params![&code, date.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let millionths = millionths.ok_or(RateError::Missing { code, date })?;
        Ok(Rate::from_millionths(millionths)?)
    }
}
