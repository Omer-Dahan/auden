//! Repository for the details of the bank accounts and for their statement rows (דפי בנק).

use auden_core::bank::{BankError, StatementEntry, parse_statement};
use auden_core::deposit::DepositError;
use auden_core::journal::{JournalError, parse_date};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::receipt::conversion;
use crate::{BankAccount, BookDb, StoreError};

/// A bank account of the business with its details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankAccountCard {
    pub account: BankAccount,
    /// From the local banks table. Empty when the code is not listed there.
    pub bank_name: String,
    /// The bookkeeping account of this bank account.
    pub ledger: u32,
    pub nickname: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementRow {
    pub id: i64,
    pub value_date: NaiveDate,
    pub debit: i64,
    pub credit: i64,
    pub reference: String,
    pub description: String,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedLine {
    pub line: usize,
    pub reason: BankError,
}

/// The outcome of an import: `total` is `inserted` plus the number of rejected lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub total: usize,
    pub inserted: usize,
    pub rejected: Vec<RejectedLine>,
}

impl BookDb {
    /// Adds a bank account with a nickname. Unlike `add_bank_account`, the bank code must be
    /// listed in the banks table.
    pub fn open_bank_account(
        &self,
        account: BankAccount,
        ledger: u32,
        nickname: &str,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM bank WHERE code = ?1)",
            [account.bank],
            |row| row.get(0),
        )?;
        if !known {
            return Err(BankError::UnknownBank(account.bank).into());
        }
        self.add_bank_account(account, ledger)?;
        tx.execute(
            "UPDATE bank_account SET nickname = ?4 \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![
                account.bank,
                account.branch,
                account.number,
                nickname.trim()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_bank_account_active(
        &self,
        account: BankAccount,
        active: bool,
    ) -> Result<(), StoreError> {
        let changed = self.connection().execute(
            "UPDATE bank_account SET active = ?4 \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![account.bank, account.branch, account.number, active],
        )?;
        if changed == 0 {
            return Err(DepositError::UnknownBankAccount.into());
        }
        Ok(())
    }

    /// All bank accounts, by bank, branch and number.
    pub fn list_bank_accounts(&self) -> Result<Vec<BankAccountCard>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT a.bank, a.branch, a.number, COALESCE(b.name, ''), a.account, a.nickname, \
             a.active FROM bank_account a LEFT JOIN bank b ON b.code = a.bank \
             ORDER BY a.bank, a.branch, a.number",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(BankAccountCard {
                account: BankAccount {
                    bank: row.get(0)?,
                    branch: row.get(1)?,
                    number: row.get(2)?,
                },
                bank_name: row.get(3)?,
                ledger: row.get(4)?,
                nickname: row.get(5)?,
                active: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Adds one statement row by hand and returns its id.
    pub fn add_statement_row(
        &self,
        account: BankAccount,
        entry: &StatementEntry,
    ) -> Result<i64, StoreError> {
        let tx = self.write()?;
        require_bank_account(&tx, account)?;
        let id = insert(&tx, account, entry)?;
        tx.commit()?;
        Ok(id)
    }

    /// Imports the rows of a CSV file. Bad lines are reported and the good ones are stored.
    /// A file without a usable header stores nothing.
    pub fn import_statement(
        &self,
        account: BankAccount,
        csv: &str,
    ) -> Result<ImportReport, StoreError> {
        let tx = self.write()?;
        require_bank_account(&tx, account)?;
        let lines = parse_statement(csv)?;
        let mut report = ImportReport {
            total: lines.len(),
            inserted: 0,
            rejected: Vec::new(),
        };
        for line in lines {
            match line.entry {
                Ok(entry) => {
                    insert(&tx, account, &entry)?;
                    report.inserted += 1;
                }
                Err(reason) => report.rejected.push(RejectedLine {
                    line: line.line,
                    reason,
                }),
            }
        }
        tx.commit()?;
        Ok(report)
    }

    /// Rows with a value date within the period, both ends included, by date and entry order.
    pub fn bank_page(
        &self,
        account: BankAccount,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<StatementRow>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        require_bank_account(self.connection(), account)?;
        let mut statement = self.connection().prepare(
            "SELECT id, value_date, debit, credit, reference, description, matched \
             FROM bank_statement_row WHERE bank = ?1 AND branch = ?2 AND number = ?3 \
             AND value_date BETWEEN ?4 AND ?5 ORDER BY value_date, id",
        )?;
        let rows = statement.query_map(
            params![
                account.bank,
                account.branch,
                account.number,
                from.to_string(),
                to.to_string()
            ],
            |row| {
                Ok(StatementRow {
                    id: row.get(0)?,
                    value_date: parse_date(&row.get::<_, String>(1)?)
                        .map_err(|err| conversion(1, err))?,
                    debit: row.get(2)?,
                    credit: row.get(3)?,
                    reference: row.get(4)?,
                    description: row.get(5)?,
                    matched: row.get(6)?,
                })
            },
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn require_bank_account(conn: &Connection, account: BankAccount) -> Result<(), StoreError> {
    conn.query_row(
        "SELECT 1 FROM bank_account WHERE bank = ?1 AND branch = ?2 AND number = ?3",
        params![account.bank, account.branch, account.number],
        |_| Ok(()),
    )
    .optional()?
    .ok_or_else(|| DepositError::UnknownBankAccount.into())
}

fn insert(
    conn: &Connection,
    account: BankAccount,
    entry: &StatementEntry,
) -> Result<i64, StoreError> {
    if entry.amount == 0 {
        return Err(BankError::ZeroAmount.into());
    }
    let amount =
        i64::try_from(entry.amount.unsigned_abs()).map_err(|_| BankError::Amount(String::new()))?;
    let (debit, credit) = if entry.amount < 0 {
        (amount, 0)
    } else {
        (0, amount)
    };
    conn.execute(
        "INSERT INTO bank_statement_row \
         (bank, branch, number, value_date, debit, credit, reference, description) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            account.bank,
            account.branch,
            account.number,
            entry.value_date.to_string(),
            debit,
            credit,
            entry.reference.trim(),
            entry.description.trim(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
