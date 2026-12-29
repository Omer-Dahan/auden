//! Repository for the chart of accounts of a book.

use auden_core::account::Account;
use rusqlite::types::Type;
use rusqlite::{Row, params};

use crate::{BookDb, StoreError};

impl BookDb {
    /// Adds an account. Its code must not be taken.
    pub fn add_account(&self, account: &Account) -> Result<(), StoreError> {
        account.validate()?;
        let added = self.connection().execute(
            "INSERT INTO account (code, name, side, type, sort_code, vat_code, report_section) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (code) DO NOTHING",
            params![
                account.code,
                account.name.trim(),
                account.side.code(),
                account.kind.code(),
                account.sort_code,
                account.vat_code,
                account.report_section.trim(),
            ],
        )?;
        if added == 0 {
            return Err(StoreError::DuplicateAccount(account.code));
        }
        Ok(())
    }

    /// The chart of accounts, ordered by code.
    pub fn list_accounts(&self) -> Result<Vec<Account>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT code, name, side, type, sort_code, vat_code, report_section \
             FROM account ORDER BY code",
        )?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Account> {
    let conversion =
        |column, err| rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err));
    Ok(Account {
        code: row.get(0)?,
        name: row.get(1)?,
        side: row
            .get::<_, String>(2)?
            .parse()
            .map_err(|err| conversion(2, err))?,
        kind: row
            .get::<_, String>(3)?
            .parse()
            .map_err(|err| conversion(3, err))?,
        sort_code: row.get(4)?,
        vat_code: row.get(5)?,
        report_section: row.get(6)?,
    })
}
