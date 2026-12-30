//! Repository for the customer and supplier cards of a book.

use auden_core::customer::{CardKind, Customer, CustomerError, TaxId, WithholdingRate};
use auden_core::document::DocumentError;
use rusqlite::types::Type;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, params};

use crate::{BookDb, StoreError, journal};

const SELECT: &str = "SELECT id, name, kind, tax_id, address, city, contact, phone, email, \
                      payment_days, withholding, active, vat_dealer FROM customer";

/// A stored card with the number the book gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerCard {
    pub id: i64,
    pub customer: Customer,
}

impl BookDb {
    /// Adds a card and returns its number. The name is trimmed and must not be empty.
    pub fn add_customer(&self, customer: &Customer) -> Result<i64, StoreError> {
        let name = customer.name.trim();
        if name.is_empty() {
            return Err(CustomerError::EmptyName.into());
        }
        self.connection().execute(
            "INSERT INTO customer (name, kind, tax_id, address, city, contact, phone, email, \
             payment_days, withholding, active, vat_dealer) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                name,
                customer.kind.code(),
                customer.tax_id.as_ref().map(|id| id.as_str()),
                customer.address,
                customer.city,
                customer.contact,
                customer.phone,
                customer.email,
                customer.payment_days,
                customer.withholding.hundredths(),
                customer.active,
                customer.vat_dealer,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    /// All cards, ordered by name.
    pub fn list_customers(&self) -> Result<Vec<CustomerCard>, StoreError> {
        self.search_customers("")
    }

    /// Cards with `text` anywhere in the name, ID, city, contact, phone or email, ordered by
    /// name. Latin letters match in either case. An empty text matches every card.
    pub fn search_customers(&self, text: &str) -> Result<Vec<CustomerCard>, StoreError> {
        // instr rather than LIKE, so that % and _ are searched for literally.
        let mut statement = self.connection().prepare(&format!(
            "{SELECT} WHERE ?1 = '' \
             OR instr(lower(name), lower(?1)) OR instr(tax_id, ?1) \
             OR instr(lower(city), lower(?1)) OR instr(lower(contact), lower(?1)) \
             OR instr(phone, ?1) OR instr(lower(email), lower(?1)) \
             ORDER BY name, id"
        ))?;
        let rows = statement.query_map([text.trim()], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn find_customer(&self, id: i64) -> Result<CustomerCard, StoreError> {
        read_card(self.connection(), id)
    }

    /// Gives a customer a ledger account of their own, or with `None` returns them to the
    /// book's receivable account. Entries already posted stay where they are.
    pub fn set_customer_account(&self, id: i64, account: Option<u32>) -> Result<(), StoreError> {
        if self.find_customer(id)?.customer.kind == CardKind::Supplier {
            return Err(DocumentError::NotACustomer(id).into());
        }
        match account {
            Some(code) => {
                journal::require_account(self.connection(), code)?;
                self.connection().execute(
                    "INSERT INTO customer_account (customer, account) VALUES (?1, ?2) \
                     ON CONFLICT (customer) DO UPDATE SET account = ?2",
                    params![id, code],
                )?;
            }
            None => {
                self.connection()
                    .execute("DELETE FROM customer_account WHERE customer = ?1", [id])?;
            }
        }
        Ok(())
    }

    pub fn customer_account(&self, id: i64) -> Result<Option<u32>, StoreError> {
        read_account(self.connection(), id)
    }

    /// Removes a card that no document or receipt refers to.
    pub fn delete_customer(&self, id: i64) -> Result<(), StoreError> {
        match self
            .connection()
            .execute("DELETE FROM customer WHERE id = ?1", [id])
        {
            Ok(0) => Err(StoreError::CustomerNotFound(id)),
            Ok(_) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(cause, _))
                if cause.code == ErrorCode::ConstraintViolation =>
            {
                Err(StoreError::CustomerInUse(id))
            }
            Err(e) => Err(e.into()),
        }
    }
}

pub(crate) fn read_card(conn: &Connection, id: i64) -> Result<CustomerCard, StoreError> {
    conn.query_row(&format!("{SELECT} WHERE id = ?1"), [id], from_row)
        .optional()?
        .ok_or(StoreError::CustomerNotFound(id))
}

pub(crate) fn read_account(conn: &Connection, id: i64) -> Result<Option<u32>, StoreError> {
    let account = conn
        .query_row(
            "SELECT account FROM customer_account WHERE customer = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(account)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<CustomerCard> {
    let tax_id = row
        .get::<_, Option<String>>(3)?
        .map(|value| TaxId::from_source(&value))
        .transpose()
        .map_err(|err| conversion(3, Type::Text, err))?;
    let withholding = WithholdingRate::from_hundredths(row.get(10)?)
        .map_err(|err| conversion(10, Type::Integer, err))?;
    Ok(CustomerCard {
        id: row.get(0)?,
        customer: Customer {
            name: row.get(1)?,
            kind: row
                .get::<_, String>(2)?
                .parse()
                .map_err(|err| conversion(2, Type::Text, err))?,
            tax_id,
            address: row.get(4)?,
            city: row.get(5)?,
            contact: row.get(6)?,
            phone: row.get(7)?,
            email: row.get(8)?,
            payment_days: row.get(9)?,
            withholding,
            active: row.get(11)?,
            vat_dealer: row.get(12)?,
        },
    })
}

pub(crate) fn conversion(
    column: usize,
    kind: Type,
    err: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, kind, Box::new(err))
}
