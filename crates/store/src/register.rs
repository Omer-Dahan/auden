//! The cash register beyond single receipts: its code tables (הגדרות קופה), copies of receipts
//! and deposits, and the donations summary (ריכוז תרומות).

use auden_core::deposit::DepositKind;
use auden_core::journal::{JournalError, parse_date};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::receipt::conversion;
use crate::{BankAccount, BookDb, Deposit, Receipt, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeList {
    ReceiptType,
    DepositType,
    Bank,
    PaymentType,
}

impl CodeList {
    pub fn code(self) -> &'static str {
        match self {
            Self::ReceiptType => "receipt_type",
            Self::DepositType => "deposit_type",
            Self::Bank => "bank",
            Self::PaymentType => "payment_type",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReceiptType => "סוגי קבלה",
            Self::DepositType => "סוגי הפקדה",
            Self::Bank => "קודי בנק",
            Self::PaymentType => "סוגי תקבול",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterCode {
    pub code: u32,
    pub name: String,
    /// Only a receipt type can be a section 46 (donation) type.
    pub section46: bool,
}

/// The donations of one donor within a period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Donor {
    pub customer: i64,
    pub name: String,
    pub tax_id: Option<String>,
    pub receipts: u32,
    pub total: i64,
}

impl BookDb {
    /// Adds the code to the table, or replaces the row that already has its number.
    pub fn save_register_code(&self, list: CodeList, row: &RegisterCode) -> Result<(), StoreError> {
        let name = row.name.trim();
        if row.code == 0 || name.is_empty() || (row.section46 && list != CodeList::ReceiptType) {
            return Err(StoreError::InvalidCode);
        }
        self.connection().execute(
            "INSERT INTO register_code (list, code, name, section46) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (list, code) DO UPDATE SET name = excluded.name, \
             section46 = excluded.section46",
            params![list.code(), row.code, name, row.section46],
        )?;
        Ok(())
    }

    pub fn register_codes(&self, list: CodeList) -> Result<Vec<RegisterCode>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT code, name, section46 FROM register_code WHERE list = ?1 ORDER BY code",
        )?;
        let codes = statement
            .query_map([list.code()], |row| {
                Ok(RegisterCode {
                    code: row.get(0)?,
                    name: row.get(1)?,
                    section46: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(codes)
    }

    pub fn remove_register_code(&self, list: CodeList, code: u32) -> Result<(), StoreError> {
        let tx = self.write()?;
        if list == CodeList::ReceiptType
            && tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM receipt_type_of WHERE type_code = ?1)",
                [code],
                |row| row.get(0),
            )?
        {
            return Err(StoreError::CodeInUse(code));
        }
        let removed = tx.execute(
            "DELETE FROM register_code WHERE list = ?1 AND code = ?2",
            params![list.code(), code],
        )?;
        if removed == 0 {
            return Err(StoreError::CodeNotFound(list.label(), code));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn section46_until(&self) -> Result<Option<NaiveDate>, StoreError> {
        let date = self.connection().query_row(
            "SELECT section46_until FROM book_settings",
            [],
            |row| {
                row.get::<_, Option<String>>(0)?
                    .map(|text| parse_date(&text).map_err(|err| conversion(0, err)))
                    .transpose()
            },
        )?;
        Ok(date)
    }

    pub fn save_section46_until(&self, date: NaiveDate) -> Result<(), StoreError> {
        self.connection().execute(
            "UPDATE book_settings SET section46_until = ?1",
            [date.to_string()],
        )?;
        Ok(())
    }

    /// A new receipt with the customer, notes, type and payment lines of an existing one. It
    /// closes no document, so what the original closed is not paid twice.
    pub fn copy_receipt(&self, number: u32, date: NaiveDate) -> Result<Receipt, StoreError> {
        let mut content = self.receipt(number)?.content;
        content.date = date;
        let receipt_type = self
            .connection()
            .query_row(
                "SELECT type_code FROM receipt_type_of WHERE receipt_number = ?1",
                [number],
                |row| row.get(0),
            )
            .optional()?;
        self.add_typed_receipt(&content, &[], receipt_type)
    }

    /// A new deposit of the same receipt lines, into the same bank account unless another is
    /// given. A receipt line is in one live deposit only, so the original has to be cancelled.
    pub fn copy_deposit(
        &self,
        kind: DepositKind,
        number: u32,
        date: NaiveDate,
        bank: Option<BankAccount>,
    ) -> Result<Deposit, StoreError> {
        let original = self.deposit(kind, number)?;
        let lines: Vec<_> = original.lines.iter().map(|line| line.source).collect();
        self.add_deposit(kind, date, bank.unwrap_or(original.bank_account), &lines)
    }

    /// Who donated within the period, both ends included: live receipts of section 46 types.
    pub fn donations(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Donor>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(
            "SELECT c.id, c.name, c.tax_id, COUNT(*), SUM(r.total) FROM receipt r \
             JOIN receipt_type_of t ON t.receipt_number = r.number \
             JOIN register_code k ON k.list = 'receipt_type' AND k.code = t.type_code \
             JOIN customer c ON c.id = r.customer \
             WHERE k.section46 = 1 AND r.date BETWEEN ?1 AND ?2 \
             AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
             GROUP BY c.id ORDER BY c.name, c.id",
        )?;
        let donors = statement
            .query_map(params![from.to_string(), to.to_string()], |row| {
                Ok(Donor {
                    customer: row.get(0)?,
                    name: row.get(1)?,
                    tax_id: row.get(2)?,
                    receipts: row.get(3)?,
                    total: row.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(donors)
    }
}

pub(crate) fn set_receipt_type(
    conn: &Connection,
    receipt: u32,
    code: u32,
) -> Result<(), StoreError> {
    let added = conn.execute(
        "INSERT INTO receipt_type_of (receipt_number, type_code) \
         SELECT ?1, code FROM register_code WHERE list = 'receipt_type' AND code = ?2",
        params![receipt, code],
    )?;
    if added == 0 {
        return Err(StoreError::CodeNotFound(
            CodeList::ReceiptType.label(),
            code,
        ));
    }
    Ok(())
}
