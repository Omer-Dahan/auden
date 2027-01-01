//! Repository for cheques: due date corrections, issued cheques, the report by due month, and
//! paying suppliers by cheque.

use auden_core::account::Side;
use auden_core::cheque::{
    ChequeDirection, ChequeError, ChequeRecord, ChequeReport, ChequeState, ChequeStatus,
    cheque_report,
};
use auden_core::customer::CardKind;
use auden_core::deposit::DepositKind;
use auden_core::document::DocumentError;
use auden_core::expense::ExpenseError;
use auden_core::journal::{EntryStatus, JournalEntry, JournalError, JournalLine, parse_date};
use chrono::{Datelike, NaiveDate};
use rusqlite::{Connection, Row, params};

use crate::receipt::{DonationError, conversion, is_donation};
use crate::{BookDb, StoreError, document, journal, withholding};

/// Which cheque a correction is about. The fields left as `None` match any cheque.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChequeSelector {
    pub number: u64,
    pub bank: Option<u32>,
    pub branch: Option<u32>,
    pub direction: Option<ChequeDirection>,
}

/// One corrected due date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChequeAuditRow {
    /// Local time with offset, RFC 3339.
    pub at: String,
    pub user: String,
    pub direction: ChequeDirection,
    pub bank: u32,
    pub branch: u32,
    pub number: u64,
    pub old_due: NaiveDate,
    pub new_due: NaiveDate,
}

/// Name of a supplier payment, also the journal reference of its entries.
pub(crate) const PAYMENT: &str = "תשלום לספק";

/// A cheque written to a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPayment {
    /// Card number of the supplier.
    pub supplier: i64,
    pub date: NaiveDate,
    /// What the payment settles on the invoices, in agorot. The cheque is written for this less
    /// the tax withheld at the rate of the supplier's card.
    pub amount: i64,
    pub bank: u32,
    pub branch: u32,
    pub cheque_number: u64,
    pub due: NaiveDate,
}

/// What a stored payment closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedPayment {
    pub number: u32,
    /// Tax withheld from the supplier, in agorot.
    pub withheld: i64,
    /// Expense invoice numbers with the amount paid on each.
    pub closed: Vec<(u32, i64)>,
}

/// An expense invoice that was not paid in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInvoice {
    pub number: u32,
    pub supplier_number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub total: i64,
    /// What is still owed.
    pub open: i64,
}

/// Where a cheque is stored. It tells apart cheques that carry the same details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChequeKey {
    /// A payment line of a receipt.
    Received { receipt: u32, line: u32 },
    /// The id of an issued cheque.
    Issued(i64),
}

/// The cheque a change is about: the one of a listed row, or the single one a selector matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChequeTarget {
    Key(ChequeKey),
    Matching(ChequeSelector),
}

impl From<ChequeKey> for ChequeTarget {
    fn from(key: ChequeKey) -> Self {
        Self::Key(key)
    }
}

impl From<ChequeSelector> for ChequeTarget {
    fn from(selector: ChequeSelector) -> Self {
        Self::Matching(selector)
    }
}

/// One cheque as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChequeRow {
    pub key: ChequeKey,
    pub cheque: ChequeRecord,
    pub state: ChequeState,
}

const CHEQUES: &str = "SELECT 'received', l.bank, l.branch, l.cheque_number, l.due_date, \
     l.amount, c.name, COALESCE(s.status, 'active'), l.receipt_number, l.line_no, \
     EXISTS (SELECT 1 FROM deposit_line d WHERE d.receipt_number = l.receipt_number \
     AND d.line_no = l.line_no AND d.cancelled = 0), \
     EXISTS (SELECT 1 FROM deposit_line d \
     JOIN journal_entry e ON e.reference = ?1 AND e.number = d.number \
     JOIN bank_linked m ON m.entry_id = e.id \
     WHERE d.kind = 'cheque' AND d.receipt_number = l.receipt_number \
     AND d.line_no = l.line_no AND d.cancelled = 0) \
     FROM receipt_line l JOIN receipt r ON r.number = l.receipt_number \
     JOIN customer c ON c.id = r.customer \
     LEFT JOIN received_cheque_status s \
     ON s.receipt_number = l.receipt_number AND s.line_no = l.line_no \
     WHERE l.method = 'cheque' \
     AND r.number NOT IN (SELECT receipt_number FROM receipt_cancellation) \
     UNION ALL \
     SELECT 'issued', bank, branch, number, due_date, amount, payee, status, id, 0, 0, \
     EXISTS (SELECT 1 FROM supplier_payment p \
     JOIN journal_entry e ON e.reference = ?2 AND e.number = p.number \
     JOIN bank_linked m ON m.entry_id = e.id WHERE p.cheque = issued_cheque.id) \
     FROM issued_cheque";

impl BookDb {
    /// Records a cheque the business wrote.
    pub fn add_issued_cheque(&self, cheque: &ChequeRecord) -> Result<(), StoreError> {
        if cheque.party.trim().is_empty() {
            return Err(ChequeError::EmptyPayee.into());
        }
        let number = i64::try_from(cheque.number).map_err(|_| ChequeError::Details)?;
        if cheque.bank == 0 || cheque.branch == 0 || number == 0 || cheque.amount <= 0 {
            return Err(ChequeError::Details.into());
        }
        self.connection().execute(
            "INSERT INTO issued_cheque (bank, branch, number, payee, amount, due_date, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                cheque.bank,
                cheque.branch,
                number,
                cheque.party.trim(),
                cheque.amount,
                cheque.due.to_string(),
                cheque.status.code(),
            ],
        )?;
        Ok(())
    }

    /// The expense invoices of a supplier dated up to `as_of` that payments did not cover, the
    /// earliest due first.
    pub fn open_invoices(
        &self,
        supplier: i64,
        as_of: NaiveDate,
    ) -> Result<Vec<OpenInvoice>, StoreError> {
        open_invoices(self.connection(), supplier, as_of)
    }

    /// Records a cheque to a supplier, closes their open expense invoices with it, the earliest
    /// due first, and posts it from the bank account. Any failure stores nothing.
    pub fn pay_supplier(&self, payment: &SupplierPayment) -> Result<RecordedPayment, StoreError> {
        if payment.amount <= 0 {
            return Err(ChequeError::NonPositivePayment.into());
        }
        let cheque_number =
            i64::try_from(payment.cheque_number).map_err(|_| ChequeError::Details)?;
        if payment.bank == 0 || payment.branch == 0 || cheque_number == 0 {
            return Err(ChequeError::Details.into());
        }
        let tx = self.write()?;
        let card = self.find_customer(payment.supplier)?;
        if card.customer.kind == CardKind::Customer {
            return Err(ExpenseError::NotASupplier(card.id).into());
        }
        let used: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM issued_cheque \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3)",
            params![payment.bank, payment.branch, cheque_number],
            |row| row.get(0),
        )?;
        if used {
            return Err(ChequeError::DuplicateIssued(payment.cheque_number).into());
        }

        let mut left = payment.amount;
        let mut closed = Vec::new();
        for invoice in open_invoices(&tx, payment.supplier, payment.date)? {
            if left == 0 {
                break;
            }
            let paid = left.min(invoice.open);
            left -= paid;
            closed.push((invoice.number, paid));
        }
        if closed.is_empty() {
            return Err(ChequeError::NothingOpen.into());
        }
        if left > 0 {
            return Err(ChequeError::OverPayment {
                amount: payment.amount,
                open: payment.amount - left,
            }
            .into());
        }
        let payable = self
            .expense_accounts()?
            .payable
            .ok_or(DocumentError::MissingSetting("חשבון ספקים"))?;
        let bank = self
            .payment_accounts()?
            .bank
            .ok_or(DocumentError::MissingSetting("חשבון בנק"))?;

        let withheld = card.customer.withholding.withheld_from(payment.amount);
        let net = payment.amount - withheld;
        if net == 0 {
            return Err(ChequeError::NothingToPay.into());
        }
        let withholding_account = if withheld > 0 {
            let account = withholding::read_accounts(&tx)?
                .payable
                .ok_or(DocumentError::MissingSetting("חשבון ניכוי במקור מספקים"))?;
            Some(account)
        } else {
            None
        };

        tx.execute(
            "INSERT INTO issued_cheque (bank, branch, number, payee, amount, due_date) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                payment.bank,
                payment.branch,
                cheque_number,
                card.customer.name,
                net,
                payment.due.to_string(),
            ],
        )?;
        let number: u32 = tx.query_row(
            "INSERT INTO supplier_payment (supplier, date, amount, cheque, withheld) \
             VALUES (?1, ?2, ?3, ?4, ?5) RETURNING number",
            params![
                payment.supplier,
                payment.date.to_string(),
                payment.amount,
                tx.last_insert_rowid(),
                withheld,
            ],
            |row| row.get(0),
        )?;
        for &(invoice, amount) in &closed {
            tx.execute(
                "INSERT INTO expense_closing (invoice, amount, payment) VALUES (?1, ?2, ?3)",
                params![invoice, amount, number],
            )?;
        }
        let line = |account, side, amount| JournalLine {
            project: None,
            account,
            side,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        let mut lines = vec![
            line(payable, Side::Debit, payment.amount),
            line(bank, Side::Credit, net),
        ];
        if let Some(account) = withholding_account {
            lines.push(line(account, Side::Credit, withheld));
        }
        let entry = JournalEntry {
            date: payment.date,
            reference: PAYMENT.to_owned(),
            number,
            description: format!(
                "{PAYMENT} {}, צ'ק {}",
                card.customer.name, payment.cheque_number
            ),
            status: EntryStatus::Open,
            lines,
        };
        entry.validate()?;
        document::require_free(&tx, &entry)?;
        journal::insert(&tx, &entry)?;
        tx.commit()?;
        Ok(RecordedPayment {
            number,
            withheld,
            closed,
        })
    }

    /// Marks a cheque as active, bounced or cancelled. Its journal entry is not touched.
    pub fn set_cheque_status(
        &self,
        target: impl Into<ChequeTarget>,
        status: ChequeStatus,
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        let ChequeRow { key, .. } = find(&tx, target.into())?;
        match key {
            ChequeKey::Received { receipt, line } => tx.execute(
                "INSERT INTO received_cheque_status (receipt_number, line_no, status) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT (receipt_number, line_no) DO UPDATE SET status = excluded.status",
                params![receipt, line, status.code()],
            )?,
            ChequeKey::Issued(id) => tx.execute(
                "UPDATE issued_cheque SET status = ?2 WHERE id = ?1",
                params![id, status.code()],
            )?,
        };
        tx.commit()?;
        Ok(())
    }

    /// Changes the due date of one cheque and records it in the audit log.
    pub fn set_cheque_due_date(
        &self,
        target: impl Into<ChequeTarget>,
        due: NaiveDate,
        user: &str,
    ) -> Result<ChequeRecord, StoreError> {
        if user.trim().is_empty() {
            return Err(ChequeError::EmptyUser.into());
        }
        let tx = self.write()?;
        let ChequeRow {
            key, mut cheque, ..
        } = find(&tx, target.into())?;
        if cheque.due == due {
            return Err(ChequeError::SameDueDate(due).into());
        }
        if let ChequeKey::Received { receipt, .. } = key
            && is_donation(&tx, receipt)?
        {
            let received = self.receipt(receipt)?.content.date;
            // The year of a cheque is the later of its due year and the year it was received.
            if due.year().max(received.year()) != cheque.due.year().max(received.year()) {
                return Err(DonationError::OtherTaxYear(receipt).into());
            }
        }
        match key {
            ChequeKey::Received { receipt, line } => tx.execute(
                "UPDATE receipt_line SET due_date = ?3 \
                 WHERE receipt_number = ?1 AND line_no = ?2",
                params![receipt, line, due.to_string()],
            )?,
            ChequeKey::Issued(id) => tx.execute(
                "UPDATE issued_cheque SET due_date = ?2 WHERE id = ?1",
                params![id, due.to_string()],
            )?,
        };
        tx.execute(
            "INSERT INTO cheque_audit (at, user, direction, bank, branch, number, old_due, \
             new_due, os_user, channel) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
             (SELECT os_user FROM temp.acting), (SELECT channel FROM temp.acting))",
            params![
                chrono::Local::now().to_rfc3339(),
                user.trim(),
                cheque.direction.code(),
                cheque.bank,
                cheque.branch,
                // Read from an INTEGER column, so it fits.
                cheque.number as i64,
                cheque.due.to_string(),
                due.to_string(),
            ],
        )?;
        tx.commit()?;
        cheque.due = due;
        Ok(cheque)
    }

    /// The received and issued cheques due between `from` and `to`, by month.
    pub fn cheque_report(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<ChequeReport, StoreError> {
        if from > to {
            return Err(JournalError::InvalidPeriod { from, to }.into());
        }
        let cheques = read_cheques(self.connection())?
            .into_iter()
            .map(|row| row.cheque)
            .collect();
        Ok(cheque_report(cheques, from, to)?)
    }

    /// Every cheque of both directions with where it stands, the earliest due first.
    pub fn cheques(&self) -> Result<Vec<ChequeRow>, StoreError> {
        let mut rows = read_cheques(self.connection())?;
        rows.sort_by_key(|row| (row.cheque.due, row.cheque.number, row.key));
        Ok(rows)
    }

    /// How many received cheques due between `from` and `to` are still to be deposited, and
    /// their sum in agorot.
    pub fn cheques_to_deposit(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<(usize, i64), StoreError> {
        read_cheques(self.connection())?
            .into_iter()
            .filter(|row| {
                row.cheque.direction == ChequeDirection::Received
                    && row.state == ChequeState::Open
                    && (from..=to).contains(&row.cheque.due)
            })
            .try_fold((0, 0_i64), |(count, sum), row| {
                let sum = sum
                    .checked_add(row.cheque.amount)
                    .ok_or(ChequeError::Overflow)?;
                Ok((count + 1, sum))
            })
    }

    /// The due date corrections, oldest first.
    pub fn cheque_audit_log(&self) -> Result<Vec<ChequeAuditRow>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT at, user, direction, bank, branch, number, old_due, new_due \
             FROM cheque_audit ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(ChequeAuditRow {
                at: row.get(0)?,
                user: row.get(1)?,
                direction: direction_at(row, 2)?,
                bank: row.get(3)?,
                branch: row.get(4)?,
                number: row.get::<_, i64>(5)?.unsigned_abs(),
                old_due: date_at(row, 6)?,
                new_due: date_at(row, 7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn open_invoices(
    conn: &Connection,
    supplier: i64,
    as_of: NaiveDate,
) -> Result<Vec<OpenInvoice>, StoreError> {
    // A closing counts whatever its date: what was paid once cannot be paid again.
    let mut statement = conn.prepare(
        "SELECT number, supplier_number, date, due_date, total, total - COALESCE( \
         (SELECT SUM(amount) FROM expense_closing WHERE invoice = number), 0) AS open \
         FROM expense_invoice WHERE supplier = ?1 AND date <= ?2 AND open > 0 \
         ORDER BY due_date, number",
    )?;
    let rows = statement.query_map(params![supplier, as_of.to_string()], |row| {
        Ok(OpenInvoice {
            number: row.get(0)?,
            supplier_number: row.get(1)?,
            date: date_at(row, 2)?,
            due: date_at(row, 3)?,
            total: row.get(4)?,
            open: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The single cheque the target points at.
fn find(conn: &Connection, target: ChequeTarget) -> Result<ChequeRow, StoreError> {
    let rows = read_cheques(conn)?.into_iter();
    let selector = match target {
        ChequeTarget::Key(key) => {
            let mut rows = rows;
            return Ok(rows
                .find(|row| row.key == key)
                .ok_or(ChequeError::UnknownCheque)?);
        }
        ChequeTarget::Matching(selector) => selector,
    };
    let mut matches = rows.filter(|row| {
        let c = &row.cheque;
        c.number == selector.number
            && selector.bank.is_none_or(|bank| c.bank == bank)
            && selector.branch.is_none_or(|branch| c.branch == branch)
            && selector.direction.is_none_or(|d| c.direction == d)
    });
    let found = matches
        .next()
        .ok_or(ChequeError::NotFound(selector.number))?;
    if matches.next().is_some() {
        return Err(ChequeError::Ambiguous(selector.number).into());
    }
    Ok(found)
}

fn read_cheques(conn: &Connection) -> Result<Vec<ChequeRow>, StoreError> {
    let mut statement = conn.prepare(CHEQUES)?;
    let deposit = format!("הפקדת {}", DepositKind::Cheque.label());
    let rows = statement.query_map(params![deposit, PAYMENT], |row| {
        let direction = direction_at(row, 0)?;
        let key = match direction {
            ChequeDirection::Received => ChequeKey::Received {
                receipt: row.get(8)?,
                line: row.get(9)?,
            },
            ChequeDirection::Issued => ChequeKey::Issued(row.get(8)?),
        };
        // The tables' CHECK allows only these three values.
        let status = match row.get::<_, String>(7)?.as_str() {
            "bounced" => ChequeStatus::Bounced,
            "cancelled" => ChequeStatus::Cancelled,
            _ => ChequeStatus::Active,
        };
        let deposited: bool = row.get(10)?;
        let paid: bool = row.get(11)?;
        let state = match status {
            ChequeStatus::Bounced => ChequeState::Bounced,
            ChequeStatus::Cancelled => ChequeState::Cancelled,
            ChequeStatus::Active if paid => ChequeState::Paid,
            ChequeStatus::Active if deposited => ChequeState::Deposited,
            ChequeStatus::Active => ChequeState::Open,
        };
        let cheque = ChequeRecord {
            direction,
            bank: row.get(1)?,
            branch: row.get(2)?,
            number: row.get::<_, i64>(3)?.unsigned_abs(),
            due: date_at(row, 4)?,
            amount: row.get(5)?,
            party: row.get(6)?,
            status,
        };
        Ok(ChequeRow { key, cheque, state })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn direction_at(row: &Row<'_>, column: usize) -> rusqlite::Result<ChequeDirection> {
    Ok(match row.get::<_, String>(column)?.as_str() {
        "issued" => ChequeDirection::Issued,
        _ => ChequeDirection::Received,
    })
}

fn date_at(row: &Row<'_>, column: usize) -> rusqlite::Result<NaiveDate> {
    parse_date(&row.get::<_, String>(column)?).map_err(|err| conversion(column, err))
}
