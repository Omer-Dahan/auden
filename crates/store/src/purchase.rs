//! Repository for purchases from abroad: self invoices (חשבונית עצמית) and import declarations
//! (רשימון יבוא). Saving one gives it the next number of its type and records it in the journal.

use auden_core::customer::CardKind;
use auden_core::document::DocumentError;
use auden_core::expense::{
    ExpenseError, ExpenseLine, ExpenseTarget, ExpenseTotals, posting, vat_on,
};
use auden_core::journal::{EntryStatus, JournalEntry, parse_date};
use auden_core::vat::VatClass;
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{BookDb, StoreError, document, journal};

/// How far the VAT of a declaration may be from the rate of its account, in agorot.
const ROUNDING_TOLERANCE: u64 = 100;

const SELECT: &str = "SELECT kind, number, supplier, customs_number, date, account, goods, \
                      expenses, vat, total FROM purchase_document";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseKind {
    SelfInvoice,
    ImportDeclaration,
}

impl PurchaseKind {
    /// Stable code used in storage, also the name of the number sequence.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::SelfInvoice => "self_invoice",
            Self::ImportDeclaration => "import_declaration",
        }
    }

    /// Name of the document type, also the journal reference of its entries.
    pub fn label(self) -> &'static str {
        match self {
            Self::SelfInvoice => "חשבונית עצמית",
            Self::ImportDeclaration => "רשימון יבוא",
        }
    }
}

/// A purchase from a foreign supplier who issued no Israeli invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfInvoice {
    /// Card number of the supplier.
    pub supplier: i64,
    pub date: NaiveDate,
    /// Before VAT, in agorot. VAT is added at the book's rate.
    pub amount: i64,
    pub account: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDeclaration {
    pub customs_number: String,
    pub date: NaiveDate,
    /// Card number of the supplier.
    pub supplier: i64,
    pub account: u32,
    /// In agorot, as are the other amounts.
    pub goods: i64,
    /// VAT on import, as written on the declaration.
    pub vat: i64,
    /// Costs of the import that are part of the value VAT is charged on.
    pub expenses: i64,
}

/// A stored self invoice or import declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purchase {
    pub kind: PurchaseKind,
    pub number: u32,
    pub supplier: i64,
    /// Present on import declarations only.
    pub customs_number: Option<String>,
    pub date: NaiveDate,
    pub account: u32,
    /// The amount before VAT of a self invoice, or the goods value of a declaration.
    pub goods: i64,
    pub expenses: i64,
    pub vat: i64,
    pub total: i64,
}

impl BookDb {
    pub fn add_self_invoice(&self, invoice: &SelfInvoice) -> Result<Purchase, StoreError> {
        let rate = self.settings()?.vat_rate;
        self.add_purchase(Purchase {
            kind: PurchaseKind::SelfInvoice,
            number: 0,
            supplier: invoice.supplier,
            customs_number: None,
            date: invoice.date,
            account: invoice.account,
            goods: invoice.amount,
            expenses: 0,
            vat: vat_on(invoice.amount, rate)?,
            total: 0,
        })
    }

    pub fn add_import_declaration(
        &self,
        declaration: &ImportDeclaration,
    ) -> Result<Purchase, StoreError> {
        let customs_number = declaration.customs_number.trim();
        if customs_number.is_empty() {
            return Err(ExpenseError::EmptyCustomsNumber.into());
        }
        self.add_purchase(Purchase {
            kind: PurchaseKind::ImportDeclaration,
            number: 0,
            supplier: declaration.supplier,
            customs_number: Some(customs_number.to_owned()),
            date: declaration.date,
            account: declaration.account,
            goods: declaration.goods,
            expenses: declaration.expenses,
            vat: declaration.vat,
            total: 0,
        })
    }

    /// Both kinds dated up to `as_of`, by date.
    pub fn purchases(&self, as_of: NaiveDate) -> Result<Vec<Purchase>, StoreError> {
        let mut statement = self.connection().prepare(&format!(
            "{SELECT} WHERE date <= ?1 ORDER BY date, kind, number"
        ))?;
        let purchases = statement
            .query_map([as_of.to_string()], from_row)?
            .collect::<Result<_, _>>()?;
        Ok(purchases)
    }

    /// Stores the document and its journal entry, giving it a number and a total. Any failure
    /// stores nothing and takes no number.
    fn add_purchase(&self, mut purchase: Purchase) -> Result<Purchase, StoreError> {
        if purchase.goods <= 0 || purchase.expenses < 0 || purchase.vat < 0 {
            return Err(ExpenseError::NonPositiveAmount.into());
        }
        let net = purchase
            .goods
            .checked_add(purchase.expenses)
            .ok_or(ExpenseError::Overflow)?;
        purchase.total = net
            .checked_add(purchase.vat)
            .ok_or(ExpenseError::Overflow)?;

        let tx = self.write()?;
        let card = self.find_customer(purchase.supplier)?;
        if card.customer.kind == CardKind::Customer {
            return Err(ExpenseError::NotASupplier(card.id).into());
        }
        if let Some(customs_number) = &purchase.customs_number {
            let existing: Option<u32> = tx
                .query_row(
                    "SELECT number FROM purchase_document WHERE customs_number = ?1",
                    [customs_number],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(existing) = existing {
                return Err(ExpenseError::DuplicateCustomsNumber {
                    customs_number: customs_number.clone(),
                    existing,
                }
                .into());
            }
        }
        journal::require_account(&tx, purchase.account)?;
        let is_expense: bool = tx.query_row(
            "SELECT type = 'expense' FROM account WHERE code = ?1",
            [purchase.account],
            |row| row.get(0),
        )?;
        if !is_expense {
            return Err(ExpenseError::NotAnExpenseAccount(purchase.account).into());
        }
        let accounts = self.expense_accounts()?;
        let payable = accounts
            .payable
            .ok_or(DocumentError::MissingSetting("חשבון ספקים"))?;
        // An exempt dealer deducts no input VAT, so it is part of the expense.
        let input_vat = if self.vat_exempt() {
            None
        } else {
            // The VAT report derives input VAT from the sort code of the expense account, so
            // the document has to agree with it to be listed there with the right amount.
            let rate = input_rate(&tx, purchase.account)?;
            let expected = vat_on(net, rate)?;
            if purchase.vat.abs_diff(expected) > ROUNDING_TOLERANCE {
                return Err(ExpenseError::VatMismatch {
                    given: purchase.vat,
                    expected,
                }
                .into());
            }
            Some(
                accounts
                    .input_vat
                    .ok_or(DocumentError::MissingSetting("חשבון מע\"מ תשומות"))?,
            )
        };

        purchase.number = tx.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            [purchase.kind.code()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO purchase_document (kind, number, supplier, customs_number, date, \
             account, goods, expenses, vat, total) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                purchase.kind.code(),
                purchase.number,
                purchase.supplier,
                purchase.customs_number,
                purchase.date.to_string(),
                purchase.account,
                purchase.goods,
                purchase.expenses,
                purchase.vat,
                purchase.total,
            ],
        )?;
        let label = purchase.kind.label();
        let line = ExpenseLine {
            description: label.to_owned(),
            target: ExpenseTarget::Account(purchase.account),
            amount: net,
            vat_rate: 0,
            vat: purchase.vat,
        };
        let totals = ExpenseTotals {
            subtotal: net,
            vat: purchase.vat,
            total: purchase.total,
        };
        let entry = JournalEntry {
            date: purchase.date,
            reference: label.to_owned(),
            number: purchase.number,
            description: format!("{label} {}, {}", purchase.number, card.customer.name),
            status: EntryStatus::Open,
            lines: posting(totals, &[(purchase.account, &line)], input_vat, payable)?,
        };
        entry.validate()?;
        document::require_free(&tx, &entry)?;
        journal::insert(&tx, &entry)?;
        tx.commit()?;
        Ok(purchase)
    }
}

/// The VAT rate of an account whose sort code is one of the input classes.
fn input_rate(conn: &Connection, account: u32) -> Result<u32, StoreError> {
    let rate = conn
        .query_row(
            "SELECT s.vat_rate FROM account a JOIN sort_code s ON s.code = a.sort_code \
             WHERE a.code = ?1 AND s.vat_class IN (?2, ?3)",
            params![
                account,
                VatClass::Input.code(),
                VatClass::EquipmentInput.code()
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(rate.ok_or(ExpenseError::NotAnInputAccount(account))?)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Purchase> {
    let kind = if row.get::<_, String>(0)? == PurchaseKind::SelfInvoice.code() {
        PurchaseKind::SelfInvoice
    } else {
        PurchaseKind::ImportDeclaration
    };
    Ok(Purchase {
        kind,
        number: row.get(1)?,
        supplier: row.get(2)?,
        customs_number: row.get(3)?,
        date: parse_date(&row.get::<_, String>(4)?).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(4, Type::Text, Box::new(err))
        })?,
        account: row.get(5)?,
        goods: row.get(6)?,
        expenses: row.get(7)?,
        vat: row.get(8)?,
        total: row.get(9)?,
    })
}
