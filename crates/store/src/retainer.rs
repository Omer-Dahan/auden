//! Repository for the recurring charges of a book and the monthly run that invoices them.

use auden_core::customer::CardKind;
use auden_core::document::{DocumentContent, DocumentError, DocumentKind, DocumentLine};
use auden_core::journal::parse_date;
use auden_core::retainer::{Retainer, RetainerError};
use chrono::NaiveDate;
use rusqlite::types::Type;
use rusqlite::{Row, params};

use crate::document::{Pricing, read_document};
use crate::{BookDb, Document, StoreError};

const SELECT: &str = "SELECT id, customer, amount, vat_applies, description, item, day, \
                      from_date, to_date FROM retainer";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainerCard {
    pub id: i64,
    pub retainer: Retainer,
}

/// An invoice that a monthly run generated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainerCharge {
    pub retainer: i64,
    pub year: i32,
    pub month: u32,
    pub invoice: Document,
}

impl BookDb {
    /// Adds a retainer and returns its number.
    pub fn add_retainer(&self, retainer: &Retainer) -> Result<i64, StoreError> {
        self.check_retainer(retainer)?;
        self.connection().execute(
            "INSERT INTO retainer (customer, amount, vat_applies, description, item, day, \
             from_date, to_date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                retainer.customer,
                retainer.amount,
                retainer.vat_applies,
                retainer.description.trim(),
                retainer.item,
                retainer.day,
                retainer.from.to_string(),
                retainer.to.map(|to| to.to_string()),
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    /// Replaces the terms of a retainer. Invoices already generated are not touched.
    pub fn update_retainer(&self, id: i64, retainer: &Retainer) -> Result<(), StoreError> {
        self.check_retainer(retainer)?;
        let updated = self.connection().execute(
            "UPDATE retainer SET customer = ?1, amount = ?2, vat_applies = ?3, description = ?4, \
             item = ?5, day = ?6, from_date = ?7, to_date = ?8 WHERE id = ?9",
            params![
                retainer.customer,
                retainer.amount,
                retainer.vat_applies,
                retainer.description.trim(),
                retainer.item,
                retainer.day,
                retainer.from.to_string(),
                retainer.to.map(|to| to.to_string()),
                id,
            ],
        )?;
        if updated == 0 {
            return Err(StoreError::RetainerNotFound(id));
        }
        Ok(())
    }

    /// All retainers, by number.
    pub fn list_retainers(&self) -> Result<Vec<RetainerCard>, StoreError> {
        let mut statement = self
            .connection()
            .prepare(&format!("{SELECT} ORDER BY id"))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every generated invoice, by month and then by retainer.
    pub fn list_retainer_charges(&self) -> Result<Vec<RetainerCharge>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT retainer_id, year, month, document_id FROM retainer_charge \
             ORDER BY year, month, retainer_id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<(i64, i32, u32, i64)>, _>>()?;
        rows.into_iter()
            .map(|(retainer, year, month, document)| {
                Ok(RetainerCharge {
                    retainer,
                    year,
                    month,
                    invoice: read_document(self.connection(), document)?,
                })
            })
            .collect()
    }

    /// Issues a tax invoice for every retainer that is active in the month and was not invoiced
    /// for it yet. The invoices are numbered in the order of their dates. A failure of any of
    /// them leaves the month as it was.
    pub fn run_retainers(&self, year: i32, month: u32) -> Result<Vec<Document>, StoreError> {
        if !(1..=12).contains(&month) {
            return Err(RetainerError::Month { year, month }.into());
        }
        let tx = self.write()?;
        let mut due: Vec<(NaiveDate, RetainerCard)> = Vec::new();
        for card in self.list_retainers()? {
            let charged: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM retainer_charge \
                 WHERE retainer_id = ?1 AND year = ?2 AND month = ?3)",
                params![card.id, year, month],
                |row| row.get(0),
            )?;
            if let Some(date) = card.retainer.charge_date(year, month)?
                && !charged
            {
                due.push((date, card));
            }
        }
        due.sort_by_key(|(date, card)| (*date, card.id));
        let mut invoices = Vec::with_capacity(due.len());
        for (date, RetainerCard { id, retainer }) in due {
            let content = DocumentContent {
                kind: DocumentKind::TaxInvoice,
                date,
                due: None,
                customer: retainer.customer,
                notes: String::new(),
                lines: vec![DocumentLine {
                    project: None,
                    item: retainer.item,
                    description: retainer.description,
                    quantity: 1_000,
                    unit_price: retainer.amount,
                    sort_code: None,
                }],
            };
            let draft = self.insert_draft(&tx, &content)?;
            let pricing = match retainer.vat_applies {
                true => Pricing::BookRate,
                false => Pricing::VatFree,
            };
            let invoice = self.issue(&tx, draft, pricing)?;
            tx.execute(
                "INSERT INTO retainer_charge (retainer_id, year, month, document_id) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, year, month, invoice.id],
            )?;
            invoices.push(invoice);
        }
        tx.commit()?;
        Ok(invoices)
    }

    fn check_retainer(&self, retainer: &Retainer) -> Result<(), StoreError> {
        retainer.validate()?;
        let card = self.find_customer(retainer.customer)?;
        if card.customer.kind == CardKind::Supplier {
            return Err(DocumentError::NotACustomer(card.id).into());
        }
        if let Some(item) = retainer.item {
            self.find_item(item)?;
        }
        Ok(())
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<RetainerCard> {
    let date = |column, text: String| {
        parse_date(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err))
        })
    };
    Ok(RetainerCard {
        id: row.get(0)?,
        retainer: Retainer {
            customer: row.get(1)?,
            amount: row.get(2)?,
            vat_applies: row.get(3)?,
            description: row.get(4)?,
            item: row.get(5)?,
            day: row.get(6)?,
            from: date(7, row.get(7)?)?,
            to: row
                .get::<_, Option<String>>(8)?
                .map(|text| date(8, text))
                .transpose()?,
        },
    })
}
