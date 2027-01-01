//! Repository for the bank accounts of the business and for deposits (הפקדות).

use auden_core::bank::BankError;
use auden_core::cheque::ChequeStatus;
use auden_core::deposit::{DepositError, DepositKind, posting, total};
use auden_core::document::DocumentError;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, parse_date};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::receipt::conversion;
use crate::{BookDb, StoreError, document, journal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankAccount {
    pub bank: u32,
    pub branch: u32,
    pub number: u32,
}

/// A payment line of a receipt, numbered from 1 in the order it was entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiptLineRef {
    pub receipt: u32,
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepositLine {
    pub source: ReceiptLineRef,
    pub amount: i64,
}

/// A cash payment line that still waits to be deposited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashLine {
    pub source: ReceiptLineRef,
    pub received: NaiveDate,
    pub customer: String,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deposit {
    pub kind: DepositKind,
    pub number: u32,
    pub date: NaiveDate,
    pub bank_account: BankAccount,
    pub total: i64,
    pub status: EntryStatus,
    pub cancelled_on: Option<NaiveDate>,
    pub lines: Vec<DepositLine>,
}

impl BookDb {
    /// Adds a bank account of the business. `ledger` is the account that deposits into it debit.
    pub fn add_bank_account(&self, bank: BankAccount, ledger: u32) -> Result<(), StoreError> {
        if bank.bank == 0 || bank.branch == 0 || bank.number == 0 {
            return Err(DepositError::BankDetails.into());
        }
        if !self.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM bank WHERE code = ?1)",
            [bank.bank],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(BankError::UnknownBank(bank.bank).into());
        }
        journal::require_account(self.connection(), ledger)?;
        // Not a unique index: books that already share a ledger account must keep opening.
        let taken: bool = self.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM bank_account WHERE account = ?1 \
             AND (bank, branch, number) <> (?2, ?3, ?4))",
            params![ledger, bank.bank, bank.branch, bank.number],
            |row| row.get(0),
        )?;
        if taken {
            return Err(DepositError::LedgerInUse(ledger).into());
        }
        let added = self.connection().execute(
            "INSERT INTO bank_account (bank, branch, number, account) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT DO NOTHING",
            params![bank.bank, bank.branch, bank.number, ledger],
        )?;
        if added == 0 {
            return Err(DepositError::DuplicateBankAccount.into());
        }
        Ok(())
    }

    /// Stores a deposit under the next number of its type and posts its journal entry.
    /// Any failure stores nothing and takes no number.
    pub fn add_deposit(
        &self,
        kind: DepositKind,
        date: NaiveDate,
        bank: BankAccount,
        lines: &[ReceiptLineRef],
    ) -> Result<Deposit, StoreError> {
        let tx = self.write()?;
        let (ledger, active): (u32, bool) = tx
            .query_row(
                "SELECT account, active FROM bank_account \
                 WHERE bank = ?1 AND branch = ?2 AND number = ?3",
                params![bank.bank, bank.branch, bank.number],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(DepositError::UnknownBankAccount)?;
        if !active {
            return Err(DepositError::InactiveBankAccount.into());
        }
        let accounts = self.payment_accounts()?;
        let (source, setting) = match kind {
            DepositKind::Cash => (accounts.cash, "חשבון קופה"),
            DepositKind::Cheque => (accounts.cheque, "חשבון צ'קים"),
        };
        let source = source.ok_or(DocumentError::MissingSetting(setting))?;

        let amounts = lines
            .iter()
            .map(|&line| line_amount(&tx, kind, date, line))
            .collect::<Result<Vec<_>, _>>()?;
        let total = total(amounts)?;
        let number: u32 = tx.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            [format!("deposit_{}", kind.code())],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO deposit (kind, number, date, bank, branch, bank_number, total, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                kind.code(),
                number,
                date.to_string(),
                bank.bank,
                bank.branch,
                bank.number,
                total,
                EntryStatus::Open.code(),
            ],
        )?;
        for &line in lines {
            // The same line twice in one request fails here.
            let added = tx.execute(
                "INSERT INTO deposit_line (kind, number, receipt_number, line_no) \
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                params![kind.code(), number, line.receipt, line.line],
            )?;
            if added == 0 {
                return Err(already_deposited(line).into());
            }
        }
        let reference = format!("הפקדת {}", kind.label());
        let entry = JournalEntry {
            date,
            description: format!("{reference} {number}"),
            reference,
            number,
            status: EntryStatus::Open,
            lines: posting(ledger, source, total),
        };
        entry.validate()?;
        document::require_free(&tx, &entry)?;
        journal::insert(&tx, &entry)?;
        let deposit = read_deposit(&tx, kind, number)?;
        tx.commit()?;
        Ok(deposit)
    }

    /// The cash of live receipts that no live deposit took, the oldest first.
    pub fn cash_to_deposit(&self) -> Result<Vec<CashLine>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT l.receipt_number, l.line_no, r.date, c.name, l.amount \
             FROM receipt_line l JOIN receipt r ON r.number = l.receipt_number \
             JOIN customer c ON c.id = r.customer \
             WHERE l.method = 'cash' \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
             AND NOT EXISTS (SELECT 1 FROM deposit_line d WHERE d.receipt_number = \
             l.receipt_number AND d.line_no = l.line_no AND d.cancelled = 0) \
             ORDER BY r.date, l.receipt_number, l.line_no",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(CashLine {
                source: ReceiptLineRef {
                    receipt: row.get(0)?,
                    line: row.get(1)?,
                },
                received: parse_date(&row.get::<_, String>(2)?)
                    .map_err(|err| conversion(2, err))?,
                customer: row.get(3)?,
                amount: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether the journal entry of a deposit is matched to a line of a bank statement.
    pub fn deposit_matched(&self, kind: DepositKind, number: u32) -> Result<bool, StoreError> {
        Ok(self.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM journal_entry e JOIN bank_linked m ON m.entry_id = e.id \
             WHERE e.reference = ?1 AND e.number = ?2)",
            params![format!("הפקדת {}", kind.label()), number],
            |row| row.get(0),
        )?)
    }

    pub fn deposit(&self, kind: DepositKind, number: u32) -> Result<Deposit, StoreError> {
        read_deposit(self.connection(), kind, number)
    }

    /// Deposits dated within the period, both ends included, by date, type and number.
    pub fn list_deposits(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Deposit>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(
            "SELECT kind, number FROM deposit WHERE date BETWEEN ?1 AND ?2 \
             ORDER BY date, kind, number",
        )?;
        let keys = statement
            .query_map(params![from.to_string(), to.to_string()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        keys.into_iter()
            .map(|(kind, number)| self.deposit(kind.parse()?, number))
            .collect()
    }
}

fn already_deposited(line: ReceiptLineRef) -> DepositError {
    DepositError::AlreadyDeposited {
        receipt: line.receipt,
        line: line.line,
    }
}

/// The amount of a receipt line that may go into a deposit of this type and date.
fn line_amount(
    conn: &Connection,
    kind: DepositKind,
    date: NaiveDate,
    line: ReceiptLineRef,
) -> Result<i64, StoreError> {
    let ReceiptLineRef { receipt, line: no } = line;
    let (method, amount, received, deposited, cancelled, cheque_status) = conn
        .query_row(
            "SELECT l.method, l.amount, r.date, EXISTS (SELECT 1 FROM deposit_line d \
             WHERE d.receipt_number = l.receipt_number AND d.line_no = l.line_no AND d.cancelled = 0), \
             EXISTS (SELECT 1 FROM receipt_cancellation c WHERE c.receipt_number = r.number), \
             s.status \
             FROM receipt_line l JOIN receipt r ON r.number = l.receipt_number \
             LEFT JOIN received_cheque_status s \
             ON s.receipt_number = l.receipt_number AND s.line_no = l.line_no \
             WHERE l.receipt_number = ?1 AND l.line_no = ?2",
            params![receipt, no],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    parse_date(&row.get::<_, String>(2)?).map_err(|err| conversion(2, err))?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(DepositError::UnknownLine { receipt, line: no })?;
    if method != kind.code() {
        return Err(DepositError::WrongKind { receipt, line: no }.into());
    }
    if cancelled {
        return Err(DepositError::CancelledReceipt(receipt).into());
    }
    if cheque_status.as_deref() == Some(ChequeStatus::Bounced.code()) {
        return Err(DepositError::BouncedCheque { receipt, line: no }.into());
    }
    if cheque_status.as_deref() == Some(ChequeStatus::Cancelled.code()) {
        return Err(DepositError::CancelledCheque { receipt, line: no }.into());
    }
    if deposited {
        return Err(already_deposited(line).into());
    }
    if date < received {
        return Err(DepositError::BeforeReceipt(receipt).into());
    }
    Ok(amount)
}

fn read_deposit(conn: &Connection, kind: DepositKind, number: u32) -> Result<Deposit, StoreError> {
    let mut deposit = conn
        .query_row(
            "SELECT date, bank, branch, bank_number, total, status, \
             (SELECT date FROM deposit_cancellation c \
             WHERE c.kind = deposit.kind AND c.number = deposit.number) FROM deposit \
             WHERE kind = ?1 AND number = ?2",
            params![kind.code(), number],
            |row| {
                Ok(Deposit {
                    kind,
                    number,
                    date: parse_date(&row.get::<_, String>(0)?)
                        .map_err(|err| conversion(0, err))?,
                    bank_account: BankAccount {
                        bank: row.get(1)?,
                        branch: row.get(2)?,
                        number: row.get(3)?,
                    },
                    total: row.get(4)?,
                    status: row
                        .get::<_, String>(5)?
                        .parse()
                        .map_err(|err| conversion(5, err))?,
                    cancelled_on: row
                        .get::<_, Option<String>>(6)?
                        .map(|text| parse_date(&text).map_err(|err| conversion(6, err)))
                        .transpose()?,
                    lines: Vec::new(),
                })
            },
        )
        .optional()?
        .ok_or(StoreError::DepositNotFound(number))?;
    let mut statement = conn.prepare_cached(
        "SELECT d.receipt_number, d.line_no, l.amount FROM deposit_line d \
         JOIN receipt_line l ON l.receipt_number = d.receipt_number AND l.line_no = d.line_no \
         WHERE d.kind = ?1 AND d.number = ?2 ORDER BY d.receipt_number, d.line_no",
    )?;
    deposit.lines = statement
        .query_map(params![kind.code(), number], |row| {
            Ok(DepositLine {
                source: ReceiptLineRef {
                    receipt: row.get(0)?,
                    line: row.get(1)?,
                },
                amount: row.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(deposit)
}
