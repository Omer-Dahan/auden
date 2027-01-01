//! Repository for the list of businesses (רשימת עוסקים).

use auden_core::business::{Business, BusinessError, BusinessNumber};
use rusqlite::types::Type;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior,
    params,
};

use crate::user::SETTINGS_ACTION;
use crate::{BusinessDb, StoreError, connect};

const SELECT: &str = "SELECT name, number, type, address, phone, email, start_year, active, \
                      vat_status FROM business";

impl BusinessDb {
    /// Adds a business. The name is trimmed and must not be empty, the number must be unused.
    pub fn add_business(&self, business: &Business) -> Result<(), StoreError> {
        let name = checked_name(business)?;
        let inserted = self.conn.execute(
            "INSERT INTO business (name, number, type, address, phone, email, start_year, active, \
             vat_status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                name,
                business.number.as_str(),
                business.kind.code(),
                business.address,
                business.phone,
                business.email,
                business.start_year,
                business.active,
                business.vat_status.code(),
            ],
        );
        unique_number(inserted, &business.number)
    }

    /// Replaces the registry's details of the business registered as `number`. The number itself
    /// can change only while there is no book file, which is named after it.
    pub fn update_business(
        &self,
        number: &BusinessNumber,
        business: &Business,
    ) -> Result<(), StoreError> {
        let name = checked_name(business)?;
        if self.book_path(number)?.exists() && business.number != *number {
            return Err(StoreError::NumberHasBook);
        }
        let updated = self.conn.execute(
            "UPDATE business SET name = ?1, number = ?2, type = ?3, address = ?4, phone = ?5, \
             email = ?6, start_year = ?7, active = ?8, vat_status = ?9 WHERE number = ?10",
            params![
                name,
                business.number.as_str(),
                business.kind.code(),
                business.address,
                business.phone,
                business.email,
                business.start_year,
                business.active,
                business.vat_status.code(),
                number.as_str(),
            ],
        );
        unique_number(updated, &business.number)
    }

    /// Refuses when the business has a book that holds anything.
    pub fn check_deletable(&self, number: &BusinessNumber) -> Result<(), StoreError> {
        let path = self.book_path(number)?;
        if path.exists() && !is_empty_book(&connect(&path, OpenFlags::default())?)? {
            return Err(StoreError::BookNotEmpty);
        }
        Ok(())
    }

    /// Removes a business from the registry, together with its book file if that is empty.
    pub fn delete_business(&self, number: &BusinessNumber) -> Result<(), StoreError> {
        let path = self.book_path(number)?;
        let mut book = match path.exists() {
            true => Some(connect(&path, OpenFlags::default())?),
            false => None,
        };
        // The write lock keeps another program from filling the book between the check and the
        // removal from the registry.
        let lock = book
            .as_mut()
            .map(|c| c.transaction_with_behavior(TransactionBehavior::Immediate))
            .transpose()?;
        if let Some(lock) = &lock
            && !is_empty_book(lock)?
        {
            return Err(StoreError::BookNotEmpty);
        }
        self.conn
            .execute("DELETE FROM business WHERE number = ?1", [number.as_str()])?;
        drop(lock);
        if let Some(book) = book {
            book.close().map_err(|(_, err)| err)?;
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    /// Removes a business that an import created and whose runs were all undone. The book file
    /// is set aside rather than deleted, because it holds the log of what was done. Returns
    /// false, changing nothing, when the book holds anything besides the history of imports.
    pub fn remove_imported_business(&self, number: &BusinessNumber) -> Result<bool, StoreError> {
        let path = self.book_path(number)?;
        let book = connect(&path, OpenFlags::default())?;
        let lock = Transaction::new_unchecked(&book, TransactionBehavior::Immediate)?;
        if !holds_only_undone_imports(&lock)? {
            return Ok(false);
        }
        self.conn
            .execute("DELETE FROM business WHERE number = ?1", [number.as_str()])?;
        drop(lock);
        book.close().map_err(|(_, err)| err)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%3f");
        std::fs::rename(
            &path,
            path.with_file_name(format!("{number}.undone-{stamp}.db")),
        )?;
        Ok(true)
    }

    /// All businesses, ordered by name.
    pub fn list_businesses(&self) -> Result<Vec<Business>, StoreError> {
        let mut statement = self
            .conn
            .prepare(&format!("{SELECT} ORDER BY name, number"))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn find_business(&self, number: &BusinessNumber) -> Result<Business, StoreError> {
        self.conn
            .query_row(
                &format!("{SELECT} WHERE number = ?1"),
                [number.as_str()],
                from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::BusinessNotFound(number.clone()))
    }
}

/// The trimmed name, once the name and the number are acceptable.
fn checked_name(business: &Business) -> Result<&str, StoreError> {
    let name = business.name.trim();
    if name.is_empty() {
        return Err(BusinessError::EmptyName.into());
    }
    // A company number has a stricter length rule than the parsed type guarantees.
    BusinessNumber::parse(business.number.as_str(), business.kind)?;
    Ok(name)
}

fn unique_number(
    written: rusqlite::Result<usize>,
    number: &BusinessNumber,
) -> Result<(), StoreError> {
    match written {
        Ok(_) => Ok(()),
        // The only UNIQUE constraint a written row can hit is the number.
        Err(rusqlite::Error::SqliteFailure(cause, _))
            if cause.code == ErrorCode::ConstraintViolation
                && cause.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            Err(StoreError::DuplicateNumber(number.clone()))
        }
        Err(err) => Err(err.into()),
    }
}

fn holds_only_undone_imports(conn: &Connection) -> Result<bool, StoreError> {
    let live: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM import_run WHERE undone_at IS NULL) \
         OR EXISTS (SELECT 1 FROM security_audit WHERE action <> ?1 AND action NOT LIKE 'import%')",
        [SETTINGS_ACTION],
        |row| row.get(0),
    )?;
    Ok(!live
        && !has_rows(
            conn,
            &[
                "import_run",
                "import_row",
                "import_counter",
                "import_issue",
                "import_report",
            ],
        )?)
}

/// No rows anywhere except in the tables a new book is born with.
fn is_empty_book(conn: &Connection) -> Result<bool, StoreError> {
    if has_rows(conn, &[])? {
        return Ok(false);
    }
    // The users above start with a default administrator. Any change to them is logged here.
    let changed: bool = conn
        .prepare("SELECT 1 FROM sqlite_master WHERE name = 'security_audit'")?
        .exists([])?
        && conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM security_audit WHERE action <> ?1)",
            [SETTINGS_ACTION],
            |row| row.get(0),
        )?;
    Ok(!changed)
}

/// Whether any table besides the ones a new book is born with, and `except`, has a row.
fn has_rows(conn: &Connection, except: &[&str]) -> Result<bool, StoreError> {
    let mut statement = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         AND name NOT IN ('schema_version', 'book_settings', 'document_type', 'bank', \
         'app_user', 'role', 'role_permission', 'user_role', 'security_audit', \
         'allocation_threshold')",
    )?;
    let tables = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for table in tables {
        if except.contains(&table.as_str()) {
            continue;
        }
        let sql = format!("SELECT EXISTS (SELECT 1 FROM \"{table}\")");
        if conn.query_row(&sql, [], |row| row.get::<_, bool>(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Business> {
    Ok(Business {
        name: row.get(0)?,
        number: parsed(row, 1)?,
        kind: parsed(row, 2)?,
        address: row.get(3)?,
        phone: row.get(4)?,
        email: row.get(5)?,
        start_year: row.get(6)?,
        active: row.get(7)?,
        vat_status: parsed(row, 8)?,
    })
}

fn parsed<T>(row: &Row<'_>, column: usize) -> rusqlite::Result<T>
where
    T: std::str::FromStr<Err = BusinessError>,
{
    row.get::<_, String>(column)?
        .parse()
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err)))
}
