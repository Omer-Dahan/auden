//! The lists and screens of the settings menu (הגדרות).

use rusqlite::{Connection, OptionalExtension, params};

use crate::user::SETTINGS_ACTION;
use crate::{BankAccount, BookDb, CodeList, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingList {
    VatCode,
    BusinessStatus,
    CardType,
    ReportGroup,
    ReportSection,
    BalanceClass,
    /// One of the cash register tables, shared with the receipts.
    Register(CodeList),
}

impl SettingList {
    pub fn label(self) -> &'static str {
        match self {
            Self::VatCode => "קודי מע\"מ",
            Self::BusinessStatus => "קודי סטטוס עסק",
            Self::CardType => "קודי סוג כרטיס",
            Self::ReportGroup => "קבוצות לדוחות הכספיים",
            Self::ReportSection => "סעיפים לדוחות הכספיים",
            Self::BalanceClass => "סווגי מאזן",
            Self::Register(list) => list.label(),
        }
    }

    /// The table that holds the list and the list's key in it.
    fn storage(self) -> (&'static str, &'static str) {
        let key = match self {
            Self::VatCode => "vat_code",
            Self::BusinessStatus => "business_status",
            Self::CardType => "card_type",
            Self::ReportGroup => "report_group",
            Self::ReportSection => "report_section",
            Self::BalanceClass => "balance_class",
            Self::Register(list) => return ("register_code", list.code()),
        };
        ("setting_code", key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingCode {
    pub code: u32,
    pub name: String,
    /// The report group of a report section, and `None` in every other list.
    pub group: Option<u32>,
}

/// The next cheque number of a bank account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChequeSeries {
    pub account: BankAccount,
    pub next: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionScreen {
    Print,
    Mail,
    IsraelInvoices,
    Layout,
}

impl OptionScreen {
    fn code(self) -> &'static str {
        match self {
            Self::Print => "print",
            Self::Mail => "mail",
            Self::IsraelInvoices => "israel_invoices",
            Self::Layout => "layout",
        }
    }

    /// The keys of the screen, with their labels. Passwords and tokens are not kept in the book.
    pub fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Print => &[
                ("paper", "גודל נייר (A4 או A5)"),
                ("copies", "מספר עותקים (1 עד 9)"),
                ("scan-folder", "תיקיית סריקה"),
                ("printer", "מדפסת"),
            ],
            Self::Mail => &[
                ("sender", "כתובת השולח"),
                ("smtp-host", "שרת דואר יוצא"),
                ("smtp-port", "פורט"),
                ("smtp-user", "שם משתמש"),
                ("certificate", "קובץ תעודה לחתימה דיגיטלית"),
            ],
            Self::IsraelInvoices => &[("client-id", "מזהה לקוח"), ("user-id", "מזהה משתמש")],
            Self::Layout => &[
                ("theme", "ערכת צבעים (light או dark)"),
                ("font-size", "גודל גופן (12 עד 24)"),
                ("density", "צפיפות (comfortable או compact)"),
            ],
        }
    }

    fn accepts(self, key: &str, value: &str) -> bool {
        match (self, key) {
            (Self::Print, "paper") => matches!(value, "A4" | "A5"),
            (Self::Print, "copies") => value.parse().is_ok_and(|n: u8| (1..=9).contains(&n)),
            (Self::Mail, "smtp-port") => value.parse().is_ok_and(|port: u16| port > 0),
            (Self::Mail, "sender") => value.contains('@'),
            (Self::Layout, "theme") => matches!(value, "light" | "dark"),
            (Self::Layout, "font-size") => value.parse().is_ok_and(|n: u8| (12..=24).contains(&n)),
            (Self::Layout, "density") => matches!(value, "comfortable" | "compact"),
            _ => !value.is_empty(),
        }
    }
}

impl BookDb {
    /// Adds a code to a list. Its number must not be taken.
    pub fn add_setting_code(&self, list: SettingList, row: &SettingCode) -> Result<(), StoreError> {
        let name = row.name.trim();
        if row.code == 0 || name.is_empty() {
            return Err(StoreError::InvalidCode);
        }
        let tx = self.write()?;
        self.check_group(list, row.group)?;
        let (table, key) = list.storage();
        let added = if table == "setting_code" {
            self.connection().execute(
                "INSERT INTO setting_code (list, code, name, group_code) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (list, code) DO NOTHING",
                params![key, row.code, name, row.group],
            )?
        } else {
            self.connection().execute(
                "INSERT INTO register_code (list, code, name) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (list, code) DO NOTHING",
                params![key, row.code, name],
            )?
        };
        if added == 0 {
            return Err(StoreError::DuplicateCode(list.label(), row.code));
        }
        let subject = format!("code add {key} {}: {name:?}", row.code);
        self.audit(&tx, SETTINGS_ACTION, &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// Renames a code, and moves a report section when a group is given.
    pub fn update_setting_code(
        &self,
        list: SettingList,
        row: &SettingCode,
    ) -> Result<(), StoreError> {
        let name = row.name.trim();
        if name.is_empty() {
            return Err(StoreError::InvalidCode);
        }
        let tx = self.write()?;
        if row.group.is_some() {
            self.check_group(list, row.group)?;
        }
        let (table, key) = list.storage();
        let changed = if table == "setting_code" {
            self.connection().execute(
                "UPDATE setting_code SET name = ?3, group_code = COALESCE(?4, group_code) \
                 WHERE list = ?1 AND code = ?2",
                params![key, row.code, name, row.group],
            )?
        } else {
            self.connection().execute(
                "UPDATE register_code SET name = ?3 WHERE list = ?1 AND code = ?2",
                params![key, row.code, name],
            )?
        };
        if changed == 0 {
            return Err(StoreError::CodeNotFound(list.label(), row.code));
        }
        let subject = format!("code update {key} {}: {name:?}", row.code);
        self.audit(&tx, SETTINGS_ACTION, &subject)?;
        tx.commit()?;
        Ok(())
    }

    /// The codes of a list, ordered by number.
    pub fn setting_codes(&self, list: SettingList) -> Result<Vec<SettingCode>, StoreError> {
        let (table, key) = list.storage();
        let group = if table == "setting_code" {
            "group_code"
        } else {
            "NULL"
        };
        let mut statement = self.connection().prepare(&format!(
            "SELECT code, name, {group} FROM {table} WHERE list = ?1 ORDER BY code"
        ))?;
        let codes = statement
            .query_map([key], |row| {
                Ok(SettingCode {
                    code: row.get(0)?,
                    name: row.get(1)?,
                    group: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(codes)
    }

    /// A report section needs an existing group. No other list takes one.
    fn check_group(&self, list: SettingList, group: Option<u32>) -> Result<(), StoreError> {
        match (list, group) {
            (SettingList::ReportSection, Some(group)) => {
                let groups = self.setting_codes(SettingList::ReportGroup)?;
                if groups.iter().any(|row| row.code == group) {
                    Ok(())
                } else {
                    Err(StoreError::CodeNotFound(
                        SettingList::ReportGroup.label(),
                        group,
                    ))
                }
            }
            (SettingList::ReportSection, None) => Err(StoreError::SectionGroup),
            (_, Some(_)) => Err(StoreError::SectionGroup),
            (_, None) => Ok(()),
        }
    }

    pub fn add_cheque_series(&self, series: ChequeSeries) -> Result<(), StoreError> {
        let account = series.account;
        if series.next == 0 {
            return Err(StoreError::InvalidCode);
        }
        if !self
            .list_bank_accounts()?
            .iter()
            .any(|card| card.account == account)
        {
            return Err(auden_core::deposit::DepositError::UnknownBankAccount.into());
        }
        let tx = self.write()?;
        let added = tx.execute(
            "INSERT INTO cheque_series (bank, branch, number, next_cheque) \
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT (bank, branch, number) DO NOTHING",
            params![account.bank, account.branch, account.number, series.next],
        )?;
        if added == 0 {
            return Err(StoreError::DuplicateChequeSeries);
        }
        self.audit_cheque_series(&tx, "add", series)?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_cheque_series(&self, series: ChequeSeries) -> Result<(), StoreError> {
        let account = series.account;
        if series.next == 0 {
            return Err(StoreError::InvalidCode);
        }
        let tx = self.write()?;
        let changed = tx.execute(
            "UPDATE cheque_series SET next_cheque = ?4 \
             WHERE bank = ?1 AND branch = ?2 AND number = ?3",
            params![account.bank, account.branch, account.number, series.next],
        )?;
        if changed == 0 {
            return Err(StoreError::ChequeSeriesNotFound);
        }
        self.audit_cheque_series(&tx, "update", series)?;
        tx.commit()?;
        Ok(())
    }

    fn audit_cheque_series(
        &self,
        conn: &Connection,
        change: &str,
        series: ChequeSeries,
    ) -> Result<(), StoreError> {
        let account = series.account;
        let subject = format!(
            "cheque number {change} {}-{}-{}: {}",
            account.bank, account.branch, account.number, series.next
        );
        self.audit(conn, SETTINGS_ACTION, &subject)
    }

    pub fn cheque_series(&self) -> Result<Vec<ChequeSeries>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT bank, branch, number, next_cheque FROM cheque_series \
             ORDER BY bank, branch, number",
        )?;
        let series = statement
            .query_map([], |row| {
                Ok(ChequeSeries {
                    account: BankAccount {
                        bank: row.get(0)?,
                        branch: row.get(1)?,
                        number: row.get(2)?,
                    },
                    next: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(series)
    }

    /// Stores all the values or, when any is rejected, none.
    pub fn save_options(
        &self,
        screen: OptionScreen,
        values: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        let tx = self.write()?;
        for &(key, value) in values {
            let value = value.trim();
            let old = self.option(screen, key)?;
            let known = screen.keys().iter().any(|&(name, _)| name == key);
            if !known || !screen.accepts(key, value) {
                return Err(StoreError::InvalidOption(key.to_owned()));
            }
            tx.execute(
                "INSERT INTO book_option (screen, key, value) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (screen, key) DO UPDATE SET value = excluded.value",
                params![screen.code(), key, value],
            )?;
            if old.as_deref() != Some(value) {
                let old = old.unwrap_or_default();
                let subject = format!("{} {key}: {old:?} -> {value:?}", screen.code());
                self.audit(&tx, SETTINGS_ACTION, &subject)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn option(&self, screen: OptionScreen, key: &str) -> Result<Option<String>, StoreError> {
        let value = self
            .connection()
            .query_row(
                "SELECT value FROM book_option WHERE screen = ?1 AND key = ?2",
                params![screen.code(), key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Forgets every value of the screen.
    pub fn reset_options(&self, screen: OptionScreen) -> Result<(), StoreError> {
        let tx = self.write()?;
        let removed = tx.execute("DELETE FROM book_option WHERE screen = ?1", [screen.code()])?;
        if removed > 0 {
            self.audit(&tx, SETTINGS_ACTION, &format!("{} reset", screen.code()))?;
        }
        tx.commit()?;
        Ok(())
    }
}
