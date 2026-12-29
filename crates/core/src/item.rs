//! Item cards (כרטיסי פריטים) and item groups. Money is in agorot.

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ItemError {
    #[error("מספר פריט חייב להיות מספר חיובי")]
    ZeroNumber,
    #[error("שם הפריט הוא שדה חובה")]
    EmptyName,
    #[error("שם קבוצת הפריטים הוא שדה חובה")]
    EmptyGroupName,
    #[error("עלות ומחיר מכירה לא יכולים להיות שליליים")]
    NegativeAmount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub number: u32,
    pub name: String,
    /// Catalog number (מק"ט).
    pub part_number: String,
    pub unit: String,
    pub cost: i64,
    /// Sale price before VAT.
    pub price: i64,
    pub vat_code: Option<u32>,
    /// Item group number.
    pub group: Option<u32>,
    pub active: bool,
}

impl Item {
    pub fn validate(&self) -> Result<(), ItemError> {
        if self.number == 0 {
            return Err(ItemError::ZeroNumber);
        }
        if self.name.trim().is_empty() {
            return Err(ItemError::EmptyName);
        }
        if self.cost < 0 || self.price < 0 {
            return Err(ItemError::NegativeAmount);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemGroup {
    pub id: u32,
    pub name: String,
}
