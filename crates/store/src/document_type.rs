//! The settings of each document type: its name, its place in lists and whether issuing it
//! records it in the journal.

use auden_core::document::{DocumentError, DocumentKind};
use rusqlite::{Connection, Row, params};

use crate::{BookDb, StoreError};

const SELECT: &str = "SELECT kind, name, sort_code, posts FROM document_type";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentType {
    pub kind: DocumentKind,
    pub name: String,
    pub sort_code: u32,
    pub posts_to_journal: bool,
}

impl BookDb {
    /// All the types, by sort code.
    pub fn document_types(&self) -> Result<Vec<DocumentType>, StoreError> {
        let mut statement = self
            .connection()
            .prepare(&format!("{SELECT} ORDER BY sort_code, kind"))?;
        let types = statement
            .query_map([], from_row)?
            .collect::<Result<_, _>>()?;
        Ok(types)
    }

    pub fn document_type(&self, kind: DocumentKind) -> Result<DocumentType, StoreError> {
        read(self.connection(), kind)
    }

    /// Documents already issued stay as they were recorded.
    pub fn save_document_type(&self, settings: &DocumentType) -> Result<(), StoreError> {
        let name = settings.name.trim();
        if name.is_empty() {
            return Err(DocumentError::EmptyTypeName.into());
        }
        // Its journal lines would have to run the other way, against the delivery.
        if settings.kind == DocumentKind::Return && settings.posts_to_journal {
            return Err(DocumentError::ReturnCannotPost.into());
        }
        if settings.kind.is_stock_note() && settings.posts_to_journal {
            return Err(DocumentError::StockNoteCannotPost(settings.kind.label()).into());
        }
        self.connection().execute(
            "UPDATE document_type SET name = ?1, sort_code = ?2, posts = ?3 WHERE kind = ?4",
            params![
                name,
                settings.sort_code,
                settings.posts_to_journal,
                settings.kind.code(),
            ],
        )?;
        Ok(())
    }
}

pub(crate) fn read(conn: &Connection, kind: DocumentKind) -> Result<DocumentType, StoreError> {
    let settings = conn.query_row(
        &format!("{SELECT} WHERE kind = ?1"),
        [kind.code()],
        from_row,
    )?;
    Ok(settings)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<DocumentType> {
    let kind = row
        .get::<_, String>(0)?
        .parse()
        .map_err(|err: DocumentError| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, err.into())
        })?;
    Ok(DocumentType {
        kind,
        name: row.get(1)?,
        sort_code: row.get(2)?,
        posts_to_journal: row.get(3)?,
    })
}
