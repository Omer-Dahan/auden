//! Repository for opening balances and closed years, and the reports that start from them.

use std::collections::BTreeMap;

use auden_core::account::{AccountType, Side};
use auden_core::journal::{JournalEntry, Totals};
use auden_core::opening::{
    Balances, OpeningError, Source, YearOpening, balance_totals, opening_balances, year_start,
};
use auden_core::report::{Ledger, OpenedTrialBalance, Period, ledger_from, opened_trial_balance};
use chrono::{Datelike, NaiveDate};
use rusqlite::params;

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
        let carried: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM closed_year WHERE year = ?1)",
            [year.saturating_sub(1)],
            |row| row.get(0),
        )?;
        if carried {
            return Err(OpeningError::CarriedYear(year).into());
        }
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

    /// Closes a fiscal year, so that its balances open the next one. The profit or loss moves
    /// to `profit_account`. Later postings into a closed year are carried as well.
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
        tx.execute(
            "INSERT INTO closed_year (year, profit_account) VALUES (?1, ?2) \
             ON CONFLICT (year) DO UPDATE SET profit_account = ?2",
            params![year, profit_account],
        )?;
        // Rejects, and so rolls back, a year whose own openings do not balance.
        self.brought_forward(Period::new(next_start, next_start)?)?;
        tx.commit()?;
        Ok(())
    }

    /// The ledger of one account, starting from its opening balance.
    pub fn ledger(&self, account: u32, period: Period) -> Result<Ledger, StoreError> {
        let (opening, entries) = self.brought_forward(period)?;
        Ok(ledger_from(account, &opening, &entries, period)?)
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
        let entries = self.list_entries(NaiveDate::MIN, period.to())?;
        let opening = opening_balances(
            &self.list_accounts()?,
            &entries,
            &self.year_openings(period.to())?,
            period,
        )?;
        Ok((opening, entries))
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
