//! The layout of the home dashboard: which KPI cards and quick actions a book shows, and in
//! what order.

use rusqlite::params;

use crate::user::SETTINGS_ACTION;
use crate::{BookDb, StoreError};

/// The metrics a card can show. The ids are stable: they are what a book stores.
const CARDS: [&str; 8] = [
    "open_collect",
    "overdue",
    "income_month",
    "vat_due",
    "open_count",
    "top_debtors",
    "cheques_due",
    "expenses_month",
];

const ACTIONS: [&str; 7] = [
    "new_invoice",
    "new_receipt",
    "new_quote",
    "new_expense",
    "new_deposit",
    "reports",
    "customers",
];

const DEFAULT_CARDS: [&str; 4] = ["open_collect", "overdue", "income_month", "vat_due"];
const DEFAULT_ACTIONS: [&str; 2] = ["new_invoice", "new_receipt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSection {
    Card,
    Action,
}

impl HomeSection {
    /// Every id of the section, known to this version.
    pub fn catalog(self) -> &'static [&'static str] {
        match self {
            Self::Card => &CARDS,
            Self::Action => &ACTIONS,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Card => "כרטיס",
            Self::Action => "פעולה מהירה",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Action => "action",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomePreset {
    Accountant,
    Business,
}

/// One entry of a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeItem {
    pub id: &'static str,
    pub enabled: bool,
}

/// Both sections, each holding its whole catalog in display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeLayout {
    pub cards: Vec<HomeItem>,
    pub actions: Vec<HomeItem>,
}

impl Default for HomeLayout {
    fn default() -> Self {
        Self::showing(&DEFAULT_CARDS, &DEFAULT_ACTIONS)
    }
}

impl HomeLayout {
    /// A preset keeps the default quick actions unless it names its own.
    pub fn preset(preset: HomePreset) -> Self {
        match preset {
            HomePreset::Accountant => Self::showing(
                &["open_collect", "vat_due", "income_month", "cheques_due"],
                &["new_invoice", "new_receipt", "reports"],
            ),
            HomePreset::Business => Self::showing(
                &["open_collect", "overdue", "income_month", "top_debtors"],
                &DEFAULT_ACTIONS,
            ),
        }
    }

    /// Turns an entry on or off and, given a position counted from 1, moves it there. The
    /// other entries keep their order.
    pub fn change(
        &mut self,
        section: HomeSection,
        id: &str,
        enabled: bool,
        position: Option<usize>,
    ) -> Result<(), StoreError> {
        let items = self.section_mut(section);
        let Some(at) = items.iter().position(|item| item.id == id) else {
            return Err(StoreError::UnknownHomeId(section, id.to_owned()));
        };
        if let Some(position) = position
            && !(1..=items.len()).contains(&position)
        {
            return Err(StoreError::HomePosition(
                id.to_owned(),
                position,
                items.len(),
            ));
        }
        items[at].enabled = enabled;
        if let Some(position) = position {
            let item = items.remove(at);
            items.insert(position - 1, item);
        }
        Ok(())
    }

    fn showing(cards: &[&str], actions: &[&str]) -> Self {
        Self {
            cards: arrange(&CARDS, cards),
            actions: arrange(&ACTIONS, actions),
        }
    }

    fn section_mut(&mut self, section: HomeSection) -> &mut Vec<HomeItem> {
        match section {
            HomeSection::Card => &mut self.cards,
            HomeSection::Action => &mut self.actions,
        }
    }
}

/// The `shown` ids first, enabled and in their order, then the rest of the catalog, disabled.
fn arrange(catalog: &[&'static str], shown: &[&str]) -> Vec<HomeItem> {
    let mut items: Vec<HomeItem> = catalog
        .iter()
        .map(|&id| HomeItem {
            id,
            enabled: shown.contains(&id),
        })
        .collect();
    items.sort_by_key(|item| {
        shown
            .iter()
            .position(|&id| id == item.id)
            .unwrap_or(shown.len())
    });
    items
}

impl BookDb {
    /// The saved layout, or the default. A metric added after the layout was saved comes last
    /// and disabled; a stored id this version does not know is skipped.
    pub fn home_layout(&self) -> Result<HomeLayout, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT section, id, enabled FROM home_item ORDER BY section, position")?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if rows.is_empty() {
            return Ok(HomeLayout::default());
        }
        let mut layout = HomeLayout {
            cards: Vec::new(),
            actions: Vec::new(),
        };
        for section in [HomeSection::Card, HomeSection::Action] {
            let catalog = section.catalog();
            let items = layout.section_mut(section);
            for (stored, id, enabled) in &rows {
                let known = catalog.iter().find(|&&known| known == id);
                if stored == section.code()
                    && let Some(&id) = known
                {
                    items.push(HomeItem {
                        id,
                        enabled: *enabled,
                    });
                }
            }
            for &id in catalog {
                if !items.iter().any(|item| item.id == id) {
                    items.push(HomeItem { id, enabled: false });
                }
            }
        }
        Ok(layout)
    }

    /// Replaces the saved layout.
    pub fn save_home_layout(&self, layout: &HomeLayout) -> Result<(), StoreError> {
        let tx = self.write()?;
        // Runs on the same connection, so it reads inside the transaction.
        if self.home_layout()? == *layout {
            return Ok(());
        }
        tx.execute("DELETE FROM home_item", [])?;
        let mut summary = Vec::new();
        for (section, items) in [
            (HomeSection::Card, &layout.cards),
            (HomeSection::Action, &layout.actions),
        ] {
            for (position, item) in (1_u32..).zip(items) {
                tx.execute(
                    "INSERT INTO home_item (section, id, position, enabled) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![section.code(), item.id, position, item.enabled],
                )?;
            }
            let shown: Vec<&str> = items
                .iter()
                .filter(|item| item.enabled)
                .map(|item| item.id)
                .collect();
            summary.push(format!("{}: {}", section.code(), shown.join(",")));
        }
        let subject = format!("home: {}", summary.join("; "));
        self.audit(&tx, SETTINGS_ACTION, &subject)?;
        tx.commit()?;
        Ok(())
    }
}
