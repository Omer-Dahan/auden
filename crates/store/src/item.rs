//! Repository for the item cards and item groups of a book.

use auden_core::item::{Item, ItemError, ItemGroup};
use rusqlite::{OptionalExtension, Row, params};

use crate::{BookDb, StoreError};

const SELECT: &str = "SELECT number, name, part_number, unit, cost, price, vat_code, group_id, \
                      active FROM item";

impl BookDb {
    /// Adds a card. Its number must not be taken and its group, if any, must exist.
    pub fn add_item(&self, item: &Item) -> Result<(), StoreError> {
        item.validate()?;
        if let Some(group) = item.group {
            self.require_item_group(group)?;
        }
        let added = self.connection().execute(
            "INSERT INTO item (number, name, part_number, unit, cost, price, vat_code, group_id, \
             active) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (number) DO NOTHING",
            params![
                item.number,
                item.name.trim(),
                item.part_number.trim(),
                item.unit.trim(),
                item.cost,
                item.price,
                item.vat_code,
                item.group,
                item.active,
            ],
        )?;
        if added == 0 {
            return Err(StoreError::DuplicateItem(item.number));
        }
        Ok(())
    }

    /// Cards with `text` anywhere in the number, name or catalog number, ordered by number.
    /// Latin letters match in either case. An empty text matches every card.
    pub fn search_items(&self, text: &str) -> Result<Vec<Item>, StoreError> {
        // instr rather than LIKE, so that % and _ are searched for literally.
        let mut statement = self.connection().prepare(&format!(
            "{SELECT} WHERE ?1 = '' OR instr(number, ?1) OR instr(lower(name), lower(?1)) \
             OR instr(lower(part_number), lower(?1)) ORDER BY number"
        ))?;
        let rows = statement.query_map([text.trim()], from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn find_item(&self, number: u32) -> Result<Item, StoreError> {
        self.connection()
            .query_row(&format!("{SELECT} WHERE number = ?1"), [number], from_row)
            .optional()?
            .ok_or(StoreError::ItemNotFound(number))
    }

    /// Adds a group and returns its number.
    pub fn add_item_group(&self, name: &str) -> Result<u32, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ItemError::EmptyGroupName.into());
        }
        let id = self.connection().query_row(
            "INSERT INTO item_group (name) VALUES (?1) RETURNING id",
            [name],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// All groups, ordered by number.
    pub fn list_item_groups(&self) -> Result<Vec<ItemGroup>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT id, name FROM item_group ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(ItemGroup {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn require_item_group(&self, id: u32) -> Result<(), StoreError> {
        let found: bool = self.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM item_group WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if !found {
            return Err(StoreError::ItemGroupNotFound(id));
        }
        Ok(())
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        number: row.get(0)?,
        name: row.get(1)?,
        part_number: row.get(2)?,
        unit: row.get(3)?,
        cost: row.get(4)?,
        price: row.get(5)?,
        vat_code: row.get(6)?,
        group: row.get(7)?,
        active: row.get(8)?,
    })
}
