//! Repository for the details of the bank accounts and for their statement rows (דפי בנק).

use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;

use auden_core::bank::{BankError, StatementEntry, StatementLine, parse_statement};
use auden_core::deposit::DepositError;
use auden_core::import::Digest;
use auden_core::journal::{JournalError, parse_date};
use auden_core::report::Period;
use auden_core::search::TextFilter;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::bank_recon::checked_user;
use crate::receipt::conversion;
use crate::{BankAccount, BookDb, StoreError};

/// The balance the bank showed before the rows of `date`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankOpening {
    pub balance: i64,
    pub date: NaiveDate,
}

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
    pub opening: Option<BankOpening>,
    /// Another bank account uses the same ledger account, so their book balances are one.
    pub shared_ledger: bool,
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

/// The outcome of an import: `total` is `inserted`, `existing` and the rejected lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub total: usize,
    pub inserted: usize,
    /// Lines the account already held.
    pub existing: usize,
    pub rejected: Vec<RejectedLine>,
    /// The inserted rows, in file order.
    pub added: Vec<StatementEntry>,
    /// The number that undoes this intake. `None` when nothing was stored.
    pub intake: Option<i64>,
}

impl BookDb {
    /// Adds a bank account with a nickname.
    pub fn open_bank_account(
        &self,
        account: BankAccount,
        ledger: u32,
        nickname: &str,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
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

    /// Sets or removes the opening balance of the statement of an account.
    pub fn set_bank_opening(
        &self,
        account: BankAccount,
        opening: Option<BankOpening>,
    ) -> Result<(), StoreError> {
        let changed = self.connection().execute(
            "UPDATE bank_account SET opening_balance = ?4, opening_date = ?5 \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![
                account.bank,
                account.branch,
                account.number,
                opening.map(|opening| opening.balance),
                opening.map(|opening| opening.date.to_string()),
            ],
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
             a.active, a.opening_balance, a.opening_date, \
             (SELECT COUNT(*) FROM bank_account o WHERE o.account = a.account) > 1 \
             FROM bank_account a LEFT JOIN bank b ON b.code = a.bank \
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
                opening: opening(row, 7)?,
                shared_ledger: row.get(9)?,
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
        require_active(&tx, account)?;
        let id = insert(&tx, account, entry, None)?;
        tx.commit()?;
        Ok(id)
    }

    /// Imports the rows of a CSV text. A file without a usable header stores nothing.
    pub fn import_statement(
        &self,
        account: BankAccount,
        file_name: &str,
        csv: &str,
        user: &str,
    ) -> Result<ImportReport, StoreError> {
        let lines = parse_statement(csv)?;
        self.import_statement_lines(account, file_name, lines, user)
    }

    /// What importing the lines would do. Nothing is stored.
    pub fn preview_statement_lines(
        &self,
        account: BankAccount,
        lines: Vec<StatementLine>,
    ) -> Result<ImportReport, StoreError> {
        let tx = self.write()?;
        require_active(&tx, account)?;
        // The transaction is dropped without a commit, which rolls it back.
        let mut report = take_lines(&tx, account, lines, None)?;
        report.intake = None;
        Ok(report)
    }

    /// Stores lines read from a statement file. Bad lines are reported and the good ones
    /// are stored.
    ///
    /// A line is a repeat by its date, amount, reference and description, counted: of three
    /// equal lines in the file, an account holding two takes one. So a file imported twice
    /// adds nothing, and two equal fees of one day are both kept.
    pub fn import_statement_lines(
        &self,
        account: BankAccount,
        file_name: &str,
        lines: Vec<StatementLine>,
        user: &str,
    ) -> Result<ImportReport, StoreError> {
        let user = checked_user(user)?;
        let tx = self.write()?;
        require_active(&tx, account)?;
        let mut fingerprint = Digest::default();
        fingerprint.add(&format!("{lines:?}"));
        tx.execute(
            "INSERT INTO bank_intake (bank, branch, number, file_name, fingerprint, at, user) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                account.bank,
                account.branch,
                account.number,
                file_name,
                fingerprint.hex(),
                chrono::Local::now().to_rfc3339(),
                user,
            ],
        )?;
        let intake = tx.last_insert_rowid();
        let mut report = take_lines(&tx, account, lines, Some(intake))?;
        // A file that added nothing leaves no intake behind.
        if report.inserted == 0 {
            tx.execute("DELETE FROM bank_intake WHERE id = ?1", [intake])?;
            report.intake = None;
        }
        tx.commit()?;
        Ok(report)
    }

    /// Removes an intake and the rows it added. Returns how many rows were removed.
    /// Refused while any of them is matched.
    pub fn undo_bank_intake(&self, intake: i64) -> Result<usize, StoreError> {
        let tx = self.write()?;
        let matched: u32 = tx.query_row(
            "SELECT COUNT(DISTINCT m.statement_row) FROM bank_linked m \
             JOIN bank_statement_row r ON r.id = m.statement_row WHERE r.intake_id = ?1",
            [intake],
            |row| row.get(0),
        )?;
        if matched > 0 {
            return Err(BankError::IntakeMatched(matched).into());
        }
        let removed = tx.execute(
            "DELETE FROM bank_statement_row WHERE intake_id = ?1",
            [intake],
        )?;
        if tx.execute("DELETE FROM bank_intake WHERE id = ?1", [intake])? == 0 {
            return Err(BankError::UnknownIntake(intake).into());
        }
        tx.commit()?;
        Ok(removed)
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
            "SELECT id, value_date, debit, credit, reference, description, \
             EXISTS (SELECT 1 FROM bank_linked m WHERE m.statement_row = bank_statement_row.id) \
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

    /// The statement rows of the period that pass the filter, in all bank accounts or in one,
    /// keeping those whose ledger account has `sort_code` when one is given.
    pub fn find_bank_rows(
        &self,
        period: Period,
        account: Option<BankAccount>,
        sort_code: Option<u32>,
        filter: &TextFilter,
    ) -> Result<Vec<(BankAccount, StatementRow)>, StoreError> {
        let mut cards = self.list_bank_accounts()?;
        if let Some(wanted) = account {
            cards.retain(|card| card.account == wanted);
            if cards.is_empty() {
                return Err(DepositError::UnknownBankAccount.into());
            }
        }
        if let Some(sort_code) = sort_code {
            let accounts = self.list_accounts()?;
            cards.retain(|card| {
                accounts
                    .iter()
                    .any(|known| known.code == card.ledger && known.sort_code == Some(sort_code))
            });
        }
        let mut found = Vec::new();
        for card in cards {
            for row in self.bank_page(card.account, period.from(), period.to())? {
                // One of the two is always zero.
                if filter.matches(&row.reference, &row.description, row.debit + row.credit) {
                    found.push((card.account, row));
                }
            }
        }
        Ok(found)
    }
}

/// Stores the lines the account does not hold yet, within the caller's transaction.
fn take_lines(
    tx: &Connection,
    account: BankAccount,
    lines: Vec<StatementLine>,
    intake: Option<i64>,
) -> Result<ImportReport, StoreError> {
    let mut report = ImportReport {
        total: lines.len(),
        inserted: 0,
        existing: 0,
        rejected: Vec::new(),
        added: Vec::new(),
        intake,
    };
    // How many stored rows of each kind are still unclaimed by a line of this file.
    let mut held = HashMap::new();
    for line in lines {
        let entry = match line.entry {
            Ok(entry) => entry,
            Err(reason) => {
                report.rejected.push(RejectedLine {
                    line: line.line,
                    reason,
                });
                continue;
            }
        };
        let key = (
            entry.value_date,
            entry.amount,
            entry.reference.trim().to_owned(),
            entry.description.trim().to_owned(),
        );
        let left = match held.entry(key) {
            Slot::Occupied(slot) => slot.into_mut(),
            Slot::Vacant(slot) => slot.insert(stored(tx, account, &entry)?),
        };
        if *left > 0 {
            *left -= 1;
            report.existing += 1;
        } else {
            insert(tx, account, &entry, intake)?;
            report.inserted += 1;
            report.added.push(entry);
        }
    }
    Ok(report)
}

/// The opening balance held by the two columns from `first`.
pub(crate) fn opening(
    row: &rusqlite::Row<'_>,
    first: usize,
) -> rusqlite::Result<Option<BankOpening>> {
    let balance: Option<i64> = row.get(first)?;
    let date: Option<String> = row.get(first + 1)?;
    balance
        .zip(date)
        .map(|(balance, date)| {
            let date = parse_date(&date).map_err(|err| conversion(first + 1, err))?;
            Ok(BankOpening { balance, date })
        })
        .transpose()
}

fn require_active(conn: &Connection, account: BankAccount) -> Result<(), StoreError> {
    let active: bool = conn
        .query_row(
            "SELECT active FROM bank_account WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![account.bank, account.branch, account.number],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(DepositError::UnknownBankAccount)?;
    if !active {
        return Err(BankError::Inactive.into());
    }
    Ok(())
}

/// How many rows of the account equal the entry.
fn stored(
    conn: &Connection,
    account: BankAccount,
    entry: &StatementEntry,
) -> Result<u32, StoreError> {
    let count = conn.query_row(
        "SELECT COUNT(*) FROM bank_statement_row WHERE bank = ?1 AND branch = ?2 \
         AND number = ?3 AND value_date = ?4 AND credit - debit = ?5 AND reference = ?6 \
         AND description = ?7",
        params![
            account.bank,
            account.branch,
            account.number,
            entry.value_date.to_string(),
            entry.amount,
            entry.reference.trim(),
            entry.description.trim(),
        ],
        |row| row.get(0),
    )?;
    Ok(count)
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
    intake: Option<i64>,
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
         (bank, branch, number, value_date, debit, credit, reference, description, intake_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            account.bank,
            account.branch,
            account.number,
            entry.value_date.to_string(),
            debit,
            credit,
            entry.reference.trim(),
            entry.description.trim(),
            intake,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
