//! Repository for supplier expense invoices. Saving one gives it the next number of its type and
//! records it in the journal.

use std::collections::BTreeMap;

use auden_core::customer::CardKind;
use auden_core::document::DocumentError;
use auden_core::expense::{
    ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget, ExpenseTotals, LABEL, posting, vat_on,
};
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, parse_date};
use auden_core::report::Period;
use auden_core::tax_allocation::{ConfirmationNumber, threshold_on};
use auden_core::vat::VatClass;
use chrono::{Days, NaiveDate};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{BookDb, Purchase, StoreError, document, journal, tax_allocation};

const COUNTER: &str = "expense_invoice";

const SELECT: &str = "SELECT number, supplier, supplier_number, date, due_date, scan_path, \
                      subtotal, vat, total, \
                      (SELECT confirmation_number FROM expense_allocation \
                       WHERE invoice = expense_invoice.number) FROM expense_invoice";

/// The accounts that expense invoices are posted to, besides the expense accounts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExpenseAccounts {
    /// ספקים
    pub payable: Option<u32>,
    /// מע"מ תשומות
    pub input_vat: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseInvoice {
    pub number: u32,
    pub totals: ExpenseTotals,
    /// `due` is always set, and every line names the account it was charged to.
    pub content: ExpenseContent,
    /// The account of each line, in the order of the lines.
    pub accounts: Vec<u32>,
    /// The number the supplier got from the tax authority.
    pub allocation: Option<ConfirmationNumber>,
}

/// Input VAT of invoices that are above the threshold and have no allocation number. It stays in
/// the VAT report's totals; whether to deduct it is the accountant's decision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnallocatedInputs {
    pub count: usize,
    pub vat: i64,
}

/// What is owed to one supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierBalance {
    pub supplier: i64,
    pub name: String,
    /// Invoices not paid in full.
    pub invoices: Vec<ExpenseInvoice>,
    /// What was already paid on those of them that were paid in part, by invoice number.
    pub paid: BTreeMap<u32, i64>,
    /// Self invoices and import declarations.
    pub purchases: Vec<Purchase>,
    pub balance: i64,
}

impl BookDb {
    pub fn expense_accounts(&self) -> Result<ExpenseAccounts, StoreError> {
        read_accounts(self.connection())
    }

    pub fn save_expense_accounts(&self, accounts: &ExpenseAccounts) -> Result<(), StoreError> {
        for code in [accounts.payable, accounts.input_vat].into_iter().flatten() {
            journal::require_account(self.connection(), code)?;
        }
        self.connection().execute(
            "UPDATE book_settings SET payable_account = ?1, input_vat_account = ?2",
            params![accounts.payable, accounts.input_vat],
        )?;
        Ok(())
    }

    /// Stores an invoice and its journal entry. Any failure stores nothing and takes no number.
    /// An exempt dealer deducts no input VAT, so it is charged to the expense accounts.
    pub fn add_expense_invoice(
        &self,
        content: &ExpenseContent,
    ) -> Result<ExpenseInvoice, StoreError> {
        self.add_numbered_expense_invoice(content, None)
    }

    /// Like [`Self::add_expense_invoice`], with the allocation number printed on the invoice.
    pub fn add_numbered_expense_invoice(
        &self,
        content: &ExpenseContent,
        allocation: Option<&ConfirmationNumber>,
    ) -> Result<ExpenseInvoice, StoreError> {
        content.validate()?;
        let totals = content.totals()?;
        let tx = self.write()?;
        let plan = self.plan_invoice(&tx, content, totals, None)?;
        let number: u32 = tx.query_row(
            "INSERT INTO document_counter (kind, last) VALUES (?1, 1) \
             ON CONFLICT (kind) DO UPDATE SET last = last + 1 RETURNING last",
            [COUNTER],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO expense_invoice (number, supplier, supplier_number, date, due_date, \
             scan_path, subtotal, vat, total) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                number,
                content.supplier,
                content.supplier_number.trim(),
                content.date.to_string(),
                plan.due.to_string(),
                content.scan_path,
                totals.subtotal,
                totals.vat,
                totals.total,
            ],
        )?;
        insert_lines(&tx, number, &plan.charges)?;
        let entry = plan.entry(number, content, totals)?;
        document::require_free(&tx, &entry)?;
        journal::insert(&tx, &entry)?;
        if let Some(allocation) = allocation {
            self.write_expense_allocation(&tx, number, allocation)?;
        }
        let invoice = read_invoice(&tx, number)?;
        tx.commit()?;
        Ok(invoice)
    }

    /// Records the supplier's allocation number, or corrects it. The number often arrives late,
    /// so a paid invoice and a closed year accept it too.
    pub fn set_expense_allocation(
        &self,
        invoice: u32,
        number: &ConfirmationNumber,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM expense_invoice WHERE number = ?1)",
            [invoice],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(ExpenseError::NotFound(invoice).into());
        }
        self.write_expense_allocation(&tx, invoice, number)?;
        tx.commit()?;
        Ok(())
    }

    fn write_expense_allocation(
        &self,
        conn: &Connection,
        invoice: u32,
        number: &ConfirmationNumber,
    ) -> Result<(), StoreError> {
        let old: Option<String> = conn
            .query_row(
                "SELECT confirmation_number FROM expense_allocation WHERE invoice = ?1",
                [invoice],
                |row| row.get(0),
            )
            .optional()?;
        if old.as_deref() == Some(number.as_str()) {
            return Ok(());
        }
        conn.execute(
            "INSERT INTO expense_allocation (invoice, confirmation_number, entered_at) \
             VALUES (?1, ?2, ?3) ON CONFLICT (invoice) DO UPDATE SET \
             confirmation_number = excluded.confirmation_number, \
             entered_at = excluded.entered_at, verified_at = NULL",
            params![invoice, number.as_str(), chrono::Local::now().to_rfc3339()],
        )?;
        let subject = format!(
            "{invoice} {} -> {}",
            old.as_deref().unwrap_or("-"),
            number.as_str()
        );
        self.audit(conn, "expense-allocation-set", &subject)
    }

    /// Whether the input VAT of such an invoice depends on an allocation number: it has VAT the
    /// business deducts, and its amount before VAT is above the threshold of its date.
    pub fn expense_needs_allocation(
        &self,
        date: NaiveDate,
        totals: &ExpenseTotals,
    ) -> Result<bool, StoreError> {
        if self.vat_exempt() || totals.vat == 0 {
            return Ok(false);
        }
        let thresholds = tax_allocation::read_thresholds(self.connection())?;
        Ok(threshold_on(&thresholds, date).is_some_and(|threshold| totals.subtotal > threshold))
    }

    /// The invoices dated within the period that need an allocation number and have none.
    pub fn unallocated_inputs(&self, period: Period) -> Result<UnallocatedInputs, StoreError> {
        let mut missing = UnallocatedInputs::default();
        for invoice in self.list_expense_invoices(period.from(), period.to())? {
            if invoice.allocation.is_none()
                && self.expense_needs_allocation(invoice.content.date, &invoice.totals)?
            {
                missing.count += 1;
                missing.vat = missing
                    .vat
                    .checked_add(invoice.totals.vat)
                    .ok_or(ExpenseError::Overflow)?;
            }
        }
        Ok(missing)
    }

    /// The rules shared by adding and editing an invoice. `own` is the number of the edited one.
    pub(crate) fn plan_invoice<'a>(
        &self,
        tx: &Connection,
        content: &'a ExpenseContent,
        totals: ExpenseTotals,
        own: Option<u32>,
    ) -> Result<Plan<'a>, StoreError> {
        let supplier_number = content.supplier_number.trim();
        let card = self.find_customer(content.supplier)?;
        if card.customer.kind == CardKind::Customer {
            return Err(ExpenseError::NotASupplier(card.id).into());
        }
        let existing: Option<u32> = tx
            .query_row(
                "SELECT number FROM expense_invoice \
                 WHERE supplier = ?1 AND supplier_number = ?2 AND date = ?3 AND number IS NOT ?4",
                params![
                    content.supplier,
                    supplier_number,
                    content.date.to_string(),
                    own
                ],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing) = existing {
            return Err(ExpenseError::Duplicate {
                supplier_number: supplier_number.to_owned(),
                date: content.date,
                existing,
            }
            .into());
        }
        let charges = content
            .lines
            .iter()
            .map(|line| Ok((expense_account(tx, line.target)?, line)))
            .collect::<Result<Vec<_>, StoreError>>()?;
        check_vat_split(tx, &charges)?;
        let accounts = read_accounts(tx)?;
        let payable = accounts
            .payable
            .ok_or(DocumentError::MissingSetting("חשבון ספקים"))?;
        let input_vat = if self.vat_exempt() || totals.vat == 0 {
            None
        } else {
            Some(
                accounts
                    .input_vat
                    .ok_or(DocumentError::MissingSetting("חשבון מע\"מ תשומות"))?,
            )
        };
        let due = match content.due {
            Some(due) => due,
            None => content
                .date
                .checked_add_days(Days::new(card.customer.payment_days.into()))
                .ok_or(ExpenseError::Overflow)?,
        };
        Ok(Plan {
            charges,
            input_vat,
            payable,
            due,
        })
    }

    /// Expense invoices dated within the period, both ends included, by number.
    pub fn list_expense_invoices(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<ExpenseInvoice>, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let mut statement = self.connection().prepare(
            "SELECT number FROM expense_invoice WHERE date BETWEEN ?1 AND ?2 ORDER BY number",
        )?;
        let numbers = statement
            .query_map(params![from.to_string(), to.to_string()], |row| row.get(0))?
            .collect::<Result<Vec<u32>, _>>()?;
        numbers
            .into_iter()
            .map(|number| read_invoice(self.connection(), number))
            .collect()
    }

    /// Suppliers with open invoices or purchase documents dated up to `as_of`, by name, counting
    /// the payments dated up to then. Payments do not close purchase documents.
    pub fn supplier_balances(&self, as_of: NaiveDate) -> Result<Vec<SupplierBalance>, StoreError> {
        let mut balances = Vec::<SupplierBalance>::new();
        for invoice in self.list_expense_invoices(NaiveDate::MIN, as_of)? {
            let paid: i64 = self.connection().query_row(
                "SELECT COALESCE(SUM(c.amount), 0) FROM expense_closing c \
                 LEFT JOIN supplier_payment p ON p.number = c.payment \
                 WHERE c.invoice = ?1 AND (p.date IS NULL OR p.date <= ?2)",
                params![invoice.number, as_of.to_string()],
                |row| row.get(0),
            )?;
            if paid >= invoice.totals.total {
                continue;
            }
            let entry = self.supplier_entry(&mut balances, invoice.content.supplier)?;
            entry.add(invoice.totals.total - paid)?;
            if paid > 0 {
                entry.paid.insert(invoice.number, paid);
            }
            entry.invoices.push(invoice);
        }
        for purchase in self.purchases(as_of)? {
            let entry = self.supplier_entry(&mut balances, purchase.supplier)?;
            entry.add(purchase.total)?;
            entry.purchases.push(purchase);
        }
        balances.sort_by(|a, b| (&a.name, a.supplier).cmp(&(&b.name, b.supplier)));
        Ok(balances)
    }

    fn supplier_entry<'a>(
        &self,
        balances: &'a mut Vec<SupplierBalance>,
        supplier: i64,
    ) -> Result<&'a mut SupplierBalance, StoreError> {
        let index = match balances.iter().position(|b| b.supplier == supplier) {
            Some(index) => index,
            None => {
                balances.push(SupplierBalance {
                    supplier,
                    name: self.find_customer(supplier)?.customer.name,
                    invoices: Vec::new(),
                    paid: BTreeMap::new(),
                    purchases: Vec::new(),
                    balance: 0,
                });
                balances.len() - 1
            }
        };
        Ok(&mut balances[index])
    }
}

impl SupplierBalance {
    fn add(&mut self, amount: i64) -> Result<(), ExpenseError> {
        self.balance = self
            .balance
            .checked_add(amount)
            .ok_or(ExpenseError::Overflow)?;
        Ok(())
    }
}

/// What storing an invoice needs besides its content.
pub(crate) struct Plan<'a> {
    pub(crate) charges: Vec<(u32, &'a ExpenseLine)>,
    input_vat: Option<u32>,
    payable: u32,
    pub(crate) due: NaiveDate,
}

impl Plan<'_> {
    pub(crate) fn entry(
        &self,
        number: u32,
        content: &ExpenseContent,
        totals: ExpenseTotals,
    ) -> Result<JournalEntry, StoreError> {
        let supplier_number = content.supplier_number.trim();
        let entry = JournalEntry {
            date: content.date,
            reference: LABEL.to_owned(),
            number,
            description: format!("{LABEL} {number}, ספק {supplier_number}"),
            status: EntryStatus::Open,
            lines: posting(totals, &self.charges, self.input_vat, self.payable)?,
        };
        entry.validate()?;
        Ok(entry)
    }
}

fn read_accounts(conn: &Connection) -> Result<ExpenseAccounts, StoreError> {
    let accounts = conn.query_row(
        "SELECT payable_account, input_vat_account FROM book_settings",
        [],
        |row| {
            Ok(ExpenseAccounts {
                payable: row.get(0)?,
                input_vat: row.get(1)?,
            })
        },
    )?;
    Ok(accounts)
}

/// The entry holds one input VAT line. The report divides it between inputs and equipment by
/// the sort code rates, so an invoice charging both must carry VAT at those rates.
fn check_vat_split(conn: &Connection, charges: &[(u32, &ExpenseLine)]) -> Result<(), StoreError> {
    let mut statement = conn.prepare(
        "SELECT s.vat_class, s.vat_rate FROM account a JOIN sort_code s ON s.code = a.sort_code \
         WHERE a.code = ?1",
    )?;
    let (mut inputs, mut equipment, mut mismatch) = (false, false, None);
    for &(account, line) in charges {
        let found: Option<(String, u32)> = statement
            .query_row([account], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((class, rate)) = found else {
            continue;
        };
        if class == VatClass::Input.code() {
            inputs = true;
        } else if class == VatClass::EquipmentInput.code() {
            equipment = true;
        } else {
            continue;
        }
        let expected = vat_on(line.amount, rate)?;
        // Suppliers round differently, by up to a shekel.
        if line.vat.abs_diff(expected) > 100 || (line.vat == 0) != (expected == 0) {
            mismatch = Some(ExpenseError::VatSplit {
                given: line.vat,
                expected,
            });
        }
    }
    match mismatch {
        Some(error) if inputs && equipment => Err(error.into()),
        _ => Ok(()),
    }
}

fn expense_account(conn: &Connection, target: ExpenseTarget) -> Result<u32, StoreError> {
    match target {
        ExpenseTarget::Account(code) => {
            journal::require_account(conn, code)?;
            let is_expense: bool = conn.query_row(
                "SELECT type = 'expense' FROM account WHERE code = ?1",
                [code],
                |row| row.get(0),
            )?;
            if !is_expense {
                return Err(ExpenseError::NotAnExpenseAccount(code).into());
            }
            Ok(code)
        }
        ExpenseTarget::SortCode(sort_code) => {
            let code = conn
                .query_row(
                    "SELECT code FROM account WHERE type = 'expense' AND sort_code = ?1 \
                     ORDER BY code LIMIT 1",
                    [sort_code],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(code.ok_or(ExpenseError::NoExpenseAccount(sort_code))?)
        }
    }
}

pub(crate) fn insert_lines(
    conn: &Connection,
    number: u32,
    charges: &[(u32, &ExpenseLine)],
) -> Result<(), StoreError> {
    for (line_no, &(account, line)) in (1_i64..).zip(charges) {
        let sort_code = match line.target {
            ExpenseTarget::SortCode(code) => Some(code),
            ExpenseTarget::Account(_) => None,
        };
        conn.execute(
            "INSERT INTO expense_invoice_line (invoice, line_no, description, account, \
             sort_code, amount, vat_rate, vat) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                number,
                line_no,
                line.description.trim(),
                account,
                sort_code,
                line.amount,
                line.vat_rate,
                line.vat,
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_invoice(conn: &Connection, number: u32) -> Result<ExpenseInvoice, StoreError> {
    let mut invoice = conn.query_row(&format!("{SELECT} WHERE number = ?1"), [number], from_row)?;
    let mut statement = conn.prepare_cached(
        "SELECT description, account, sort_code, amount, vat_rate, vat \
         FROM expense_invoice_line WHERE invoice = ?1 ORDER BY line_no",
    )?;
    let rows = statement.query_map([number], |row| {
        let account: u32 = row.get(1)?;
        let target = row
            .get::<_, Option<u32>>(2)?
            .map_or(ExpenseTarget::Account(account), ExpenseTarget::SortCode);
        let line = ExpenseLine {
            description: row.get(0)?,
            target,
            amount: row.get(3)?,
            vat_rate: row.get(4)?,
            vat: row.get(5)?,
        };
        Ok((account, line))
    })?;
    for row in rows {
        let (account, line) = row?;
        invoice.accounts.push(account);
        invoice.content.lines.push(line);
    }
    Ok(invoice)
}

/// The invoice without its lines, which are read separately.
fn from_row(row: &Row<'_>) -> rusqlite::Result<ExpenseInvoice> {
    let date = |column: usize| {
        parse_date(&row.get::<_, String>(column)?).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err))
        })
    };
    Ok(ExpenseInvoice {
        number: row.get(0)?,
        totals: ExpenseTotals {
            subtotal: row.get(6)?,
            vat: row.get(7)?,
            total: row.get(8)?,
        },
        content: ExpenseContent {
            supplier: row.get(1)?,
            supplier_number: row.get(2)?,
            date: date(3)?,
            due: Some(date(4)?),
            scan_path: row.get(5)?,
            lines: Vec::new(),
        },
        accounts: Vec::new(),
        allocation: row
            .get::<_, Option<String>>(9)?
            .map(|text| {
                ConfirmationNumber::parse(&text)
                    .map_err(|err| crate::customer::conversion(9, Type::Text, err))
            })
            .transpose()?,
    })
}
