//! Repository for the budget of a book.

use auden_core::budget::BudgetAmount;
use rusqlite::{Transaction, TransactionBehavior, params};

use crate::{BookDb, StoreError, journal};

impl BookDb {
    /// Records the budget of an account for a month, replacing what was recorded before.
    pub fn set_budget(&self, budget: &BudgetAmount) -> Result<(), StoreError> {
        budget.validate()?;
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        journal::require_account(&tx, budget.account)?;
        tx.execute(
            "INSERT INTO budget (account, year, month, amount) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (account, year, month) DO UPDATE SET amount = excluded.amount",
            params![budget.account, budget.year, budget.month, budget.amount],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The budget of the years `from` to `to`, both included, by account, year and month.
    pub fn list_budgets(&self, from: i32, to: i32) -> Result<Vec<BudgetAmount>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT account, year, month, amount FROM budget WHERE year BETWEEN ?1 AND ?2 \
             ORDER BY account, year, month",
        )?;
        let rows = statement.query_map([from, to], |row| {
            Ok(BudgetAmount {
                account: row.get(0)?,
                year: row.get(1)?,
                month: row.get(2)?,
                amount: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
