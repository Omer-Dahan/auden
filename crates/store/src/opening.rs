//! Repository for opening balances and closed years, and the reports that start from them.

use std::collections::BTreeMap;

use auden_core::account::{AccountType, Side};
use auden_core::journal::{EntryStatus, JournalEntry, Totals};
use auden_core::opening::{
    Balances, OpeningError, Source, YearOpening, balance_totals, opening_balances, year_start,
};
use auden_core::report::{
    Ledger, OpenedTrialBalance, Period, ledger_from_numbered, opened_trial_balance,
};
use chrono::{Datelike, Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};

use crate::journal::require_account;
use crate::{BookDb, StoreError};

impl BookDb {
    /// Sets the opening balance of one account for a fiscal year, zero removes it. The year's set
    /// may be unbalanced while it is typed in; the sums are returned, and reports refuse it
    /// until they agree.
    pub fn set_opening(
        &self,
        year: i32,
        account: u32,
        side: Side,
        amount: i64,
    ) -> Result<Totals, StoreError> {
        if amount < 0 {
            return Err(OpeningError::NegativeAmount.into());
        }
        year_start(year, self.profile()?.fiscal_start_month)?;
        let tx = self.write()?;
        require_account(&tx, account)?;
        require_not_carried(&tx, year)?;
        if amount == 0 {
            tx.execute(
                "DELETE FROM opening_balance WHERE year = ?1 AND account = ?2",
                params![year, account],
            )?;
        } else {
            tx.execute(
                "INSERT INTO opening_balance (year, account, side, amount) \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (year, account) DO UPDATE SET side = ?3, amount = ?4",
                params![year, account, side.code(), amount],
            )?;
        }
        let typed = self.typed_openings()?.remove(&year).unwrap_or_default();
        let totals = balance_totals(&typed)?;
        tx.commit()?;
        Ok(totals)
    }

    /// A new opening balance of an imported batch, inside a transaction of the caller.
    pub(crate) fn insert_opening(
        &self,
        conn: &Connection,
        year: i32,
        account: u32,
        side: Side,
        amount: i64,
    ) -> Result<(), StoreError> {
        year_start(year, self.profile()?.fiscal_start_month)?;
        require_account(conn, account)?;
        require_not_carried(conn, year)?;
        conn.execute(
            "INSERT INTO opening_balance (year, account, side, amount) VALUES (?1, ?2, ?3, ?4)",
            params![year, account, side.code(), amount],
        )?;
        Ok(())
    }

    /// Closes a fiscal year, so that its balances open the next one. The profit or loss moves
    /// to `profit_account`, and the year is locked against writes until [`BookDb::reopen_year`].
    pub fn close_year(&self, year: i32, profit_account: u32) -> Result<(), StoreError> {
        let month = self.profile()?.fiscal_start_month;
        let next = year.checked_add(1).ok_or(OpeningError::InvalidYear(year))?;
        let next_start = year_start(next, month)?;
        let tx = self.write()?;
        let account = self
            .list_accounts()?
            .into_iter()
            .find(|account| account.code == profit_account)
            .ok_or(StoreError::AccountNotFound(profit_account))?;
        if account.kind != AccountType::Equity {
            return Err(OpeningError::ProfitAccount(profit_account).into());
        }
        if self.typed_openings()?.contains_key(&next) {
            return Err(OpeningError::NextYearTyped(next).into());
        }
        // Another profit account would change what the closed year carries forward.
        let closed_into = closed_profit_account(&tx, year)?;
        if closed_into.is_some_and(|account| account != profit_account) {
            return Err(OpeningError::AlreadyClosed(year).into());
        }
        // A draft left inside a closed year could be neither posted nor deleted.
        if closed_into.is_none() {
            require_no_drafts(&tx, year, year_start(year, month)?, next_start)?;
        }
        let closed = tx.execute(
            "INSERT INTO closed_year (year, profit_account) VALUES (?1, ?2) \
             ON CONFLICT (year) DO NOTHING",
            params![year, profit_account],
        )?;
        if closed > 0 {
            let subject = format!("{year}, profit account {profit_account}");
            self.audit(&tx, "year-close", &subject)?;
        }
        // Rejects, and so rolls back, a year whose own openings do not balance.
        self.brought_forward(Period::new(next_start, next_start)?)?;
        tx.commit()?;
        Ok(())
    }

    /// Opens a closed year for writing again and records who did it and why. Later closed
    /// years carry its balances, so they are reopened first.
    pub fn reopen_year(&self, year: i32, user: &str, reason: &str) -> Result<(), StoreError> {
        let (user, reason) = (user.trim(), reason.trim());
        if user.is_empty() {
            return Err(OpeningError::EmptyUser.into());
        }
        if reason.is_empty() {
            return Err(OpeningError::EmptyReason.into());
        }
        let tx = self.write()?;
        let profit_account =
            closed_profit_account(&tx, year)?.ok_or(OpeningError::NotClosed(year))?;
        let later: Option<i32> = tx.query_row(
            "SELECT MAX(year) FROM closed_year WHERE year > ?1",
            [year],
            |row| row.get(0),
        )?;
        if let Some(later) = later {
            return Err(OpeningError::LaterYearClosed(later).into());
        }
        tx.execute("DELETE FROM closed_year WHERE year = ?1", [year])?;
        tx.execute(
            "INSERT INTO year_audit (at, user, year, reason, profit_account, os_user, channel) \
             VALUES (?1, ?2, ?3, ?4, ?5, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
            params![
                Local::now().to_rfc3339(),
                user,
                year,
                reason,
                profit_account
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The reopenings of closed years, oldest first.
    pub fn year_audit_log(&self) -> Result<Vec<YearAuditRow>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT at, user, year, reason FROM year_audit ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(YearAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                year: row.get(2)?,
                reason: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The ledger of one account, starting from its opening balance.
    pub fn ledger(&self, account: u32, period: Period) -> Result<Ledger, StoreError> {
        let (opening, ids, entries) = self.brought_forward_numbered(period)?;
        let numbered = ids.into_iter().zip(&entries);
        Ok(ledger_from_numbered(account, &opening, numbered, period)?)
    }

    pub fn opened_trial_balance(&self, period: Period) -> Result<OpenedTrialBalance, StoreError> {
        let (opening, entries) = self.brought_forward(period)?;
        Ok(opened_trial_balance(
            &self.list_accounts()?,
            &opening,
            &entries,
            period,
        )?)
    }

    /// The balances brought into the period, with the history they were computed from.
    pub(crate) fn brought_forward(
        &self,
        period: Period,
    ) -> Result<(Balances, Vec<JournalEntry>), StoreError> {
        let (opening, _, entries) = self.brought_forward_numbered(period)?;
        Ok((opening, entries))
    }

    /// [`BookDb::brought_forward`] with the ids of the entries, in the same order.
    fn brought_forward_numbered(
        &self,
        period: Period,
    ) -> Result<(Balances, Vec<i64>, Vec<JournalEntry>), StoreError> {
        let (ids, entries): (Vec<i64>, Vec<JournalEntry>) = self
            .list_numbered_entries(NaiveDate::MIN, period.to())?
            .into_iter()
            .unzip();
        let opening = opening_balances(
            &self.list_accounts()?,
            &entries,
            &self.year_openings(period.to())?,
            period,
        )?;
        Ok((opening, ids, entries))
    }

    fn typed_openings(&self) -> Result<BTreeMap<i32, Balances>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT year, account, CASE side WHEN 'debit' THEN amount ELSE -amount END \
             FROM opening_balance",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let mut years = BTreeMap::<i32, Balances>::new();
        for row in rows {
            let (year, account, balance) = row?;
            years.entry(year).or_default().insert(account, balance);
        }
        Ok(years)
    }

    /// The years starting by `until` that have opening balances, oldest first.
    fn year_openings(&self, until: NaiveDate) -> Result<Vec<YearOpening>, StoreError> {
        let month = self.profile()?.fiscal_start_month;
        let mut sources: BTreeMap<i32, Source> = self
            .typed_openings()?
            .into_iter()
            .map(|(year, typed)| (year, Source::Typed(typed)))
            .collect();
        let mut statement = self
            .connection()
            .prepare("SELECT year + 1, profit_account FROM closed_year")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        for row in rows {
            let (year, profit_account) = row?;
            sources.insert(year, Source::Closed { profit_account });
        }
        let mut years = Vec::new();
        for (year, source) in sources {
            if year <= until.year() {
                let start = year_start(year, month)?;
                if start <= until {
                    years.push(YearOpening {
                        year,
                        start,
                        source,
                    });
                }
            }
        }
        Ok(years)
    }
}

/// The reopening of a closed year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    pub year: i32,
    pub reason: String,
}

/// The profit account a year was closed into, `None` while it is open.
fn closed_profit_account(conn: &Connection, year: i32) -> Result<Option<u32>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT profit_account FROM closed_year WHERE year = ?1",
            [year],
            |row| row.get(0),
        )
        .optional()?)
}

/// A year after a closed one opens with its balances, so none are typed for it.
fn require_not_carried(conn: &Connection, year: i32) -> Result<(), StoreError> {
    let carried: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM closed_year WHERE year = ?1)",
        [year.saturating_sub(1)],
        |row| row.get(0),
    )?;
    if carried {
        return Err(OpeningError::CarriedYear(year).into());
    }
    Ok(())
}

fn require_no_drafts(
    conn: &Connection,
    year: i32,
    first_day: NaiveDate,
    next_day: NaiveDate,
) -> Result<(), StoreError> {
    let ids = conn
        .prepare(
            "SELECT id FROM journal_entry WHERE status = ?1 AND date >= ?2 AND date < ?3 \
             ORDER BY id",
        )?
        .query_map(
            params![
                EntryStatus::Draft.code(),
                first_day.to_string(),
                next_day.to_string()
            ],
            |row| row.get::<_, i64>(0),
        )?
        .map(|id| id.map(|id| id.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Ok(());
    }
    Err(OpeningError::OpenDrafts {
        year,
        ids: ids.join(", "),
    }
    .into())
}
