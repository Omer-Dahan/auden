//! Decides what a table holds, maps its columns to the import model and builds the batch.
//!
//! Everything here works on the table in memory: no cell value leaves the machine.

use std::collections::{BTreeMap, BTreeSet};

use auden_core::account::Side;
use auden_core::import::{Digest, ImportBatch, Issue, Section, Severity, Source};

use crate::table::{Cell, DateBasis, DateOrder, Sheet, TableError, Workbook};

mod build;
mod words;

pub use build::{Built, Options};

macro_rules! fields {
    ($($name:ident = $code:literal, $label:literal;)*) => {
        /// A target field of the import model.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Field { $($name),* }

        impl Field {
            const ALL: &[Self] = &[$(Self::$name),*];

            /// Stable code used on the command line and in saved templates.
            pub fn code(self) -> &'static str {
                match self { $(Self::$name => $code),* }
            }

            /// Hebrew, for the user.
            pub fn label(self) -> &'static str {
                match self { $(Self::$name => $label),* }
            }
        }
    };
}

fields! {
    AccountCode = "account-code", "קוד חשבון";
    AccountName = "account-name", "שם חשבון";
    AccountKind = "account-type", "סוג חשבון";
    SortCode = "sort-code", "קוד מיון";
    Code = "card-code", "מספר כרטיס";
    Name = "name", "שם";
    FirstName = "first-name", "שם פרטי";
    CardKind = "card-type", "סוג כרטיס";
    TaxId = "id-number", "ת\"ז או ח.פ";
    VatNumber = "vat-number", "מספר עוסק";
    Address = "address", "כתובת";
    City = "city", "עיר";
    Contact = "contact", "איש קשר";
    PhonePrefix = "phone-prefix", "קידומת טלפון";
    Phone = "phone", "טלפון";
    Email = "email", "דוא\"ל";
    PaymentDays = "payment-days", "ימי אשראי";
    Withholding = "withholding", "ניכוי מס במקור";
    VatDealer = "vat-dealer", "עוסק מורשה";
    Year = "year", "שנה";
    Date = "date", "תאריך";
    DueDate = "due-date", "תאריך פירעון";
    Amount = "amount", "סכום";
    Debit = "debit", "חובה";
    Credit = "credit", "זכות";
    Account = "account", "חשבון";
    DebitAccount = "debit-account", "חשבון חובה";
    CreditAccount = "credit-account", "חשבון זכות";
    Reference = "reference", "אסמכתא";
    Description = "description", "פרטים";
    Project = "project", "קוד פרוייקט";
    RecordType = "record-type", "מסמך או קבלה";
    DocType = "document-type", "סוג מסמך";
    Number = "number", "מספר מסמך";
    Customer = "customer", "מספר לקוח";
    Quantity = "quantity", "כמות";
    UnitPrice = "unit-price", "מחיר ליחידה";
    LineTotal = "line-total", "סכום שורה";
    Total = "total", "סה\"כ כולל מע\"מ";
    PaymentMethod = "payment-method", "אמצעי תשלום";
    ChequeNumber = "cheque-number", "מספר צ'ק";
    Bank = "bank-code", "קוד בנק";
    Branch = "branch", "מספר סניף";
    ItemNumber = "item-number", "מספר פריט";
    ItemName = "item-name", "שם פריט";
    PartNumber = "part-number", "מק\"ט";
    Unit = "unit", "יחידה";
    Cost = "cost", "מחיר עלות";
    Price = "price", "מחיר מכירה";
    Stock = "stock", "יתרת מלאי";
}

impl Field {
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|field| field.code() == code)
    }

    pub fn codes() -> impl Iterator<Item = &'static str> {
        Self::ALL.iter().map(|field| field.code())
    }

    fn is_date(self) -> bool {
        matches!(self, Self::Date | Self::DueDate)
    }

    fn is_number(self) -> bool {
        matches!(
            self,
            Self::Amount
                | Self::Debit
                | Self::Credit
                | Self::LineTotal
                | Self::Total
                | Self::Quantity
                | Self::UnitPrice
                | Self::Cost
                | Self::Price
                | Self::Stock
                | Self::AccountCode
                | Self::Account
                | Self::DebitAccount
                | Self::CreditAccount
                | Self::ItemNumber
                | Self::Number
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    Accounts,
    /// Customer and supplier cards.
    Cards,
    Openings,
    Journal,
    Documents,
    Receipts,
    Items,
    /// A count of stock. The import model has no stock, so it maps but builds nothing.
    StockCount,
    Bank,
}

impl Entity {
    pub const ALL: [Self; 9] = [
        Self::Accounts,
        Self::Cards,
        Self::Openings,
        Self::Journal,
        Self::Documents,
        Self::Receipts,
        Self::Items,
        Self::StockCount,
        Self::Bank,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Accounts => "accounts",
            Self::Cards => "cards",
            Self::Openings => "openings",
            Self::Journal => "journal",
            Self::Documents => "documents",
            Self::Receipts => "receipts",
            Self::Items => "items",
            Self::StockCount => "stock-count",
            Self::Bank => "bank",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Accounts => "חשבונות",
            Self::Cards => "לקוחות וספקים",
            Self::Openings => "יתרות פתיחה",
            Self::Journal => "תנועות יומן",
            Self::Documents => "מסמכים",
            Self::Receipts => "קבלות",
            Self::Items => "פריטים",
            Self::StockCount => "ספירת מלאי",
            Self::Bank => "שורות בנק",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|entity| entity.code() == code)
    }

    /// The target fields a column of this kind of table can be given.
    pub fn fields(self) -> impl Iterator<Item = Field> {
        words::of(self).iter().map(|&(field, _)| field)
    }

    /// Each requirement is met when every field of one of its alternatives is mapped.
    fn required(self) -> &'static [&'static [&'static [Field]]] {
        use Field::*;
        match self {
            Self::Accounts => &[&[&[AccountCode]], &[&[AccountName]], &[&[AccountKind]]],
            Self::Cards => &[&[&[Name]]],
            Self::Openings => &[&[&[Account]], &[&[Amount], &[Debit, Credit]]],
            Self::Journal => &[
                &[&[Date]],
                &[&[Amount], &[Debit, Credit]],
                &[&[DebitAccount, CreditAccount], &[Account, Reference]],
            ],
            Self::Documents => &[
                &[&[Number]],
                &[&[Date]],
                &[&[Customer], &[Name]],
                &[&[LineTotal], &[UnitPrice], &[Total]],
            ],
            Self::Receipts => &[
                &[&[Number]],
                &[&[Date]],
                &[&[Customer], &[Name]],
                &[&[Amount], &[LineTotal]],
            ],
            Self::Items => &[&[&[ItemNumber]], &[&[ItemName]]],
            Self::StockCount => &[&[&[ItemNumber]], &[&[Stock]]],
            Self::Bank => &[&[&[Date]], &[&[Amount], &[Debit, Credit]]],
        }
    }

    /// The side a positive signed amount stands for when the file is not reversed. A bank
    /// statement is written from the bank's side, so money in is its credit.
    pub fn positive_side(self) -> Side {
        match self {
            Self::Bank => Side::Credit,
            _ => Side::Debit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub entity: Entity,
    /// 0 to 100.
    pub confidence: u8,
    /// One line, Hebrew.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub header: String,
    pub field: Option<Field>,
    /// Suggestions for a column left open.
    pub candidates: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMapping {
    pub entity: Entity,
    /// One per column of the sheet, in order.
    pub columns: Vec<Column>,
    /// The source writes debit and credit the other way round.
    pub reversed: bool,
    /// Date orders the user chose, by column. Other columns follow their own values.
    pub date_orders: BTreeMap<usize, DateOrder>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MappingError {
    #[error("חסר שיוך לשדות חובה: {}. יש לשייך להם עמודות לפני הייבוא", .0.join(", "))]
    Missing(Vec<String>),
}

/// The one sheet with content, with or without a header row. A table without one is mapped by
/// hand.
pub fn sheet_of(book: &Workbook) -> Result<&Sheet, TableError> {
    let used: Vec<&Sheet> = book
        .sheets
        .iter()
        .filter(|sheet| sheet.header.is_some() || !sheet.rows.is_empty())
        .collect();
    match used.as_slice() {
        [] => Err(TableError::Empty),
        [sheet] => Ok(sheet),
        several => {
            let names: Vec<&str> = several.iter().map(|sheet| sheet.name.as_str()).collect();
            Err(TableError::SeveralSheets(names.join(", ")))
        }
    }
}

fn width(sheet: &Sheet) -> usize {
    let cells = sheet.rows.iter().map(|row| row.cells.len()).max();
    sheet.columns.len().max(cells.unwrap_or(0))
}

fn headers(sheet: &Sheet) -> Vec<String> {
    (0..width(sheet))
        .map(|at| match sheet.columns.get(at) {
            Some(name) if !name.trim().is_empty() => name.trim().to_owned(),
            _ => format!("עמודה {}", at + 1),
        })
        .collect()
}

/// Lower case, without quote marks, with single spaces.
fn normalize(header: &str) -> String {
    let spaced: String = header
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '׳' | '״' | '\u{200E}' | '\u{200F}'))
        .map(|c| if c == '_' { ' ' } else { c })
        .collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    words.join(" ").trim_end_matches([':', '.']).to_lowercase()
}

/// The column a file of rejected rows adds. It does not change the shape of the table, so that
/// a corrected file finds the template of the original one.
pub const REASON_COLUMN: &str = "סיבת הדחייה";

/// Normalized headers, numbered so that repeated names stay apart.
fn header_keys(sheet: &Sheet) -> Vec<String> {
    let mut seen = BTreeMap::<String, u32>::new();
    headers(sheet)
        .iter()
        .map(|header| {
            let name = normalize(header);
            let times = seen.entry(name.clone()).or_default();
            *times += 1;
            format!("{name}#{times}")
        })
        .collect()
}

/// Identifies files of the same shape. A table without headers has none, since its width alone
/// says nothing about what it holds.
pub fn signature(sheet: &Sheet) -> Option<String> {
    sheet.header?;
    let mut digest = Digest::default();
    let reason = format!("{REASON_COLUMN}#");
    for key in header_keys(sheet) {
        if !key.starts_with(&reason) {
            digest.add(&key);
        }
    }
    Some(digest.hex())
}

/// Whether most of the values of a column can be read as the field needs.
fn values_fit(sheet: &Sheet, column: usize, field: Field) -> bool {
    let mut seen = 0;
    let mut fit = 0;
    for cell in sheet
        .rows
        .iter()
        .take(50)
        .filter_map(|r| r.cells.get(column))
    {
        if matches!(cell, Cell::Empty) {
            continue;
        }
        seen += 1;
        let ok = if field.is_date() {
            cell.date(Some(DateOrder::DayFirst)).is_some()
                || cell.date(Some(DateOrder::MonthFirst)).is_some()
        } else if field.is_number() {
            cell.number().is_some()
        } else {
            true
        };
        fit += usize::from(ok);
    }
    fit * 2 >= seen
}

/// Fields that could be meant by a header the dictionary does not know.
fn candidates(entity: Entity, sheet: &Sheet, column: usize, header: &str) -> Vec<Field> {
    let name = normalize(header);
    let tokens: BTreeSet<&str> = name.split(' ').collect();
    let has_dates = sheet
        .rows
        .iter()
        .take(50)
        .filter_map(|row| row.cells.get(column))
        .any(|cell| {
            matches!(cell, Cell::Date(_)) || sheet.date_columns.iter().any(|d| d.column == column)
        });
    let mut scored: Vec<(usize, Field)> = words::of(entity)
        .iter()
        .map(|&(field, synonyms)| {
            let shared = synonyms
                .iter()
                .flat_map(|synonym| synonym.split(' '))
                .filter(|word| tokens.contains(word))
                .count()
                .min(3);
            let inside = synonyms
                .iter()
                .any(|s| s.chars().count() > 2 && name.contains(s));
            let typed = field.is_date() && has_dates;
            (
                shared * 2 + usize::from(inside) * 3 + usize::from(typed),
                field,
            )
        })
        .filter(|&(score, field)| score > 0 && values_fit(sheet, column, field))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(3).map(|(_, field)| field).collect()
}

impl ColumnMapping {
    /// The mapping the dictionary gives. Unknown columns stay open.
    pub fn propose(sheet: &Sheet, entity: Entity) -> Self {
        let headers = headers(sheet);
        let names: Vec<String> = headers.iter().map(|h| normalize(h)).collect();
        let mut fields = vec![None; headers.len()];
        if sheet.header.is_some() {
            for &(field, synonyms) in words::of(entity) {
                let found = synonyms.iter().find_map(|synonym| {
                    (0..names.len()).find(|&at| fields[at].is_none() && names[at] == *synonym)
                });
                if let Some(at) = found {
                    fields[at] = Some(field);
                }
            }
        }
        let columns = headers
            .into_iter()
            .zip(fields)
            .enumerate()
            .map(|(at, (header, field))| Column {
                candidates: match field {
                    Some(_) => Vec::new(),
                    None => candidates(entity, sheet, at, &header),
                },
                header,
                field,
            })
            .collect();
        Self {
            entity,
            columns,
            reversed: false,
            date_orders: BTreeMap::new(),
        }
    }

    /// The user's choice for one column. A field moves away from the column that had it.
    pub fn set(&mut self, column: usize, field: Option<Field>) {
        if field.is_some() {
            for other in self.columns.iter_mut().filter(|c| c.field == field) {
                other.field = None;
            }
        }
        if let Some(target) = self.columns.get_mut(column) {
            target.field = field;
            target.candidates.clear();
        }
    }

    pub fn column(&self, field: Field) -> Option<usize> {
        self.columns.iter().position(|c| c.field == Some(field))
    }

    /// The required fields that no column fills, in Hebrew.
    pub fn missing(&self) -> Vec<String> {
        let mapped = |field: &Field| self.column(*field).is_some();
        let label = |fields: &&[Field]| {
            let names: Vec<&str> = fields.iter().map(|f| f.label()).collect();
            names.join(" ו")
        };
        self.entity
            .required()
            .iter()
            .filter(|alternatives| !alternatives.iter().any(|all| all.iter().all(mapped)))
            .map(|alternatives| {
                let options: Vec<String> = alternatives.iter().map(label).collect();
                options.join(" או ")
            })
            .collect()
    }

    fn signed(&self) -> bool {
        self.column(Field::Amount).is_some()
    }

    /// What was decided once for the whole file, in Hebrew.
    pub fn rules(&self, sheet: &Sheet) -> Vec<String> {
        let mut rules = Vec::new();
        let positive = match (self.entity.positive_side(), self.reversed) {
            (Side::Debit, false) | (Side::Credit, true) => Side::Debit,
            _ => Side::Credit,
        };
        if self.signed() {
            rules.push(format!(
                "עמודת סכום אחת עם סימן: סכום חיובי הוא {}",
                positive.label()
            ));
        } else if self.column(Field::Debit).is_some() {
            let direction = if self.reversed {
                "הפוך: עמודת חובה נקראת כזכות"
            } else {
                "כפי שכתוב בכותרות"
            };
            rules.push(format!("שתי עמודות, חובה וזכות. כיוון: {direction}"));
        }
        for (at, column) in self.columns.iter().enumerate() {
            if !column.field.is_some_and(Field::is_date) {
                continue;
            }
            let decision = sheet.date_columns.iter().find(|d| d.column == at);
            let format = match (self.date_orders.get(&at), decision) {
                (Some(&order), _) => format!("{} (לפי בחירתך)", order_label(order)),
                (None, Some(d)) => match (d.order, d.basis) {
                    (Some(order), DateBasis::Assumed) => {
                        format!("{} (הנחה, אין ערך שמכריע)", order_label(order))
                    }
                    (Some(order), _) => format!("{} (לפי הערכים)", order_label(order)),
                    (None, _) => "ערכים סותרים, יש לבחור".to_owned(),
                },
                (None, None) => "תאריכים חד משמעיים".to_owned(),
            };
            rules.push(format!("תבנית התאריך בעמודה {}: {format}", column.header));
        }
        rules
    }

    /// The mapping as it is saved in a template.
    pub fn to_fields(&self, sheet: &Sheet) -> BTreeMap<String, String> {
        let mut saved = BTreeMap::from([("entity".to_owned(), self.entity.code().to_owned())]);
        if self.reversed {
            saved.insert("reversed".to_owned(), "1".to_owned());
        }
        for (at, (key, column)) in header_keys(sheet).iter().zip(&self.columns).enumerate() {
            let code = column.field.map_or("-", Field::code);
            saved.insert(format!("column:{key}"), code.to_owned());
            if let Some(&order) = self.date_orders.get(&at) {
                let value = match order {
                    DateOrder::DayFirst => "day",
                    DateOrder::MonthFirst => "month",
                };
                saved.insert(format!("date:{key}"), value.to_owned());
            }
        }
        saved
    }

    /// A saved mapping applied to a sheet. `None` when it names no known entity.
    pub fn from_fields(sheet: &Sheet, saved: &BTreeMap<String, String>) -> Option<Self> {
        let entity = Entity::from_code(saved.get("entity")?)?;
        let mut mapping = Self::propose(sheet, entity);
        mapping.reversed = saved.contains_key("reversed");
        for (at, key) in header_keys(sheet).iter().enumerate() {
            if let Some(code) = saved.get(&format!("column:{key}")) {
                mapping.set(at, Field::from_code(code));
            }
            let order = match saved.get(&format!("date:{key}")).map(String::as_str) {
                Some("day") => DateOrder::DayFirst,
                Some("month") => DateOrder::MonthFirst,
                _ => continue,
            };
            mapping.date_orders.insert(at, order);
        }
        Some(mapping)
    }
}

fn order_label(order: DateOrder) -> &'static str {
    match order {
        DateOrder::DayFirst => "יום/חודש/שנה",
        DateOrder::MonthFirst => "חודש/יום/שנה",
    }
}

/// Headers decide. Values only take some confidence away, since a template still carries its
/// explanation rows where the data will be.
fn score(sheet: &Sheet, mapping: &ColumnMapping) -> usize {
    let mapped: Vec<(usize, Field)> = mapping
        .columns
        .iter()
        .enumerate()
        .filter_map(|(at, column)| Some((at, column.field?)))
        .collect();
    let telling = mapped
        .iter()
        .filter(|(_, field)| words::telling(mapping.entity).contains(field))
        .count();
    let unfit = mapped
        .iter()
        .filter(|&&(at, field)| !values_fit(sheet, at, field))
        .count();
    let share = mapped.len() * 20 / mapping.columns.len().max(1);
    let complete = if mapping.missing().is_empty() { 40 } else { 0 };
    let penalty = unfit * 15 / mapped.len().max(1);
    (complete + (telling * 10).min(40) + share).saturating_sub(penalty)
}

/// What the table most likely holds. A table the headers say nothing about gets a low
/// confidence, and the user chooses.
pub fn detect(sheet: &Sheet) -> Detection {
    let mut best = (0, ColumnMapping::propose(sheet, Entity::Journal));
    for entity in Entity::ALL {
        let mapping = ColumnMapping::propose(sheet, entity);
        let score = score(sheet, &mapping);
        if score > best.0 {
            best = (score, mapping);
        }
    }
    let (score, mapping) = best;
    let known: Vec<&str> = mapping
        .columns
        .iter()
        .filter(|c| c.field.is_some())
        .take(4)
        .map(|c| c.header.as_str())
        .collect();
    let reason = if sheet.header.is_none() {
        "אין שורת כותרות, יש לבחור את סוג הנתונים ולשייך את העמודות ידנית".to_owned()
    } else if known.is_empty() {
        "אף כותרת אינה מוכרת, יש לבחור את סוג הנתונים".to_owned()
    } else {
        format!(
            "זוהו {} לפי הכותרות: {}",
            mapping.entity.label(),
            known.join(", ")
        )
    };
    Detection {
        entity: mapping.entity,
        confidence: score.min(100) as u8,
        reason,
    }
}
