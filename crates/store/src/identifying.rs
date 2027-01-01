//! The values that identify people and businesses, for the check that none of them is sent
//! to an AI provider.

use crate::{BookDb, BusinessDb, StoreError};

#[derive(Debug, Default, Clone)]
pub struct Identifying {
    pub names: Vec<String>,
    /// Tax ids and bank account numbers.
    pub numbers: Vec<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

const NAMES: &str = "
    SELECT name FROM customer UNION SELECT contact FROM customer
    UNION SELECT name FROM app_user UNION SELECT print_name FROM book_settings
    UNION SELECT donor_name FROM receipt_donation UNION SELECT payee FROM issued_cheque";

const NUMBERS: &str = "
    SELECT tax_id FROM customer UNION SELECT CAST(number AS TEXT) FROM bank_account
    UNION SELECT print_number FROM book_settings
    UNION SELECT institution_tax_file FROM book_settings
    UNION SELECT id_number FROM receipt_donation";

const PHONES: &str = "
    SELECT phone FROM customer UNION SELECT print_phone FROM book_settings";

const EMAILS: &str = "
    SELECT email FROM customer UNION SELECT print_email FROM book_settings";

impl BookDb {
    fn texts(&self, sql: &str) -> Result<Vec<String>, StoreError> {
        let mut statement = self.connection().prepare(sql)?;
        let rows = statement.query_map([], |row| row.get::<_, Option<String>>(0))?;
        let mut texts = Vec::new();
        for row in rows {
            texts.extend(row?.filter(|text| !text.trim().is_empty()));
        }
        Ok(texts)
    }
}

impl BusinessDb {
    /// Everything that identifies someone, in `book` and in the list of businesses.
    pub fn identifying_values(&self, book: &BookDb) -> Result<Identifying, StoreError> {
        let mut found = Identifying {
            names: book.texts(NAMES)?,
            numbers: book.texts(NUMBERS)?,
            phones: book.texts(PHONES)?,
            emails: book.texts(EMAILS)?,
        };
        for business in self.list_businesses()? {
            found.names.push(business.name);
            found.numbers.push(business.number.to_string());
            found.phones.push(business.phone);
            found.emails.push(business.email);
        }
        Ok(found)
    }
}
