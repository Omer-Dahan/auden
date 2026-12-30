//! Column mappings the user approved, found again by the header signature of a file.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};

use crate::{BookDb, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTemplate {
    pub name: String,
    pub mapping: BTreeMap<String, String>,
}

impl BookDb {
    /// Saves a mapping. It replaces the template of that name, and any other template of the
    /// same signature, so that a file always finds the mapping approved last. Keys and values
    /// hold no tabs or line breaks.
    pub fn save_import_template(
        &self,
        name: &str,
        signature: &str,
        mapping: &BTreeMap<String, String>,
    ) -> Result<(), StoreError> {
        let text: String = mapping
            .iter()
            .map(|(key, value)| format!("{key}\t{value}\n"))
            .collect();
        let tx = self.write()?;
        tx.execute(
            "DELETE FROM import_template WHERE name = ?1 OR signature = ?2",
            params![name.trim(), signature],
        )?;
        tx.execute(
            "INSERT INTO import_template (name, system, mapping, signature) \
             VALUES (?1, 'table', ?2, ?3)",
            params![name.trim(), text, signature],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn import_template_for(
        &self,
        signature: &str,
    ) -> Result<Option<ImportTemplate>, StoreError> {
        let found = self
            .connection()
            .query_row(
                "SELECT name, mapping FROM import_template WHERE signature = ?1",
                [signature],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        Ok(found.map(|(name, text)| template(name, &text)))
    }

    /// Every template of this book, by name.
    pub fn import_templates(&self) -> Result<Vec<ImportTemplate>, StoreError> {
        let templates = self
            .connection()
            .prepare("SELECT name, mapping FROM import_template ORDER BY name")?
            .query_map([], |row| {
                Ok(template(row.get(0)?, &row.get::<_, String>(1)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(templates)
    }
}

fn template(name: String, text: &str) -> ImportTemplate {
    ImportTemplate {
        name,
        mapping: decode(text),
    }
}

fn decode(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}
