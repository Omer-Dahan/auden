//! Maps the general ledger of a legacy business file into the import model. Nothing is
//! repaired: what cannot be mapped is an issue that blocks the batch.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use auden_core::account::{Account, AccountType, Side};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::import::{
    Digest, ImportBatch, ImportCustomerAccount, Issue, Row, Section, Severity, Source,
};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::vat::{SortCode, VatClass};
use chrono::NaiveDate;

use crate::sa12::{self, Book, Value};

/// Columns without which rows would be read as empty instead of being refused.
const REQUIRED: [(&str, &[&str]); 4] = [
    (
        "t_acc",
        &[
            "record_id",
            "year",
            "month",
            "line",
            "acc_code",
            "asmchta_date",
            "cust_id",
            "schum_hova",
            "schum_zchut",
        ],
    ),
    ("t_customers", &["cust_id", "cust_lname", "cartis_code_id"]),
    (
        "t_sort_code",
        &[
            "sort_code",
            "sort_code_name",
            "mam_code",
            "mam_rate",
            "dec4",
        ],
    ),
    ("t_mamcode", &["mam_code"]),
];

/// Documents of the source that this mapping does not carry.
const DOCUMENT_TABLES: [&str; 3] = ["t_hen", "t_kabala_hdr", "t_sgirat_hen"];

/// A book has no account 0, so a ledger that uses it gets this code, or the first free one
/// below it.
const ZERO_ACCOUNT_CODE: u32 = 999_999_999;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub batch: ImportBatch,
    /// Found while mapping. `ImportBatch::validate` is separate.
    pub issues: Vec<Issue>,
    /// Ledger rows with no amount, which are dropped.
    pub zero_rows: usize,
    pub summary: Summary,
    pub params: Params,
}

/// The business the file belongs to, as `t_params` has it. Empty where it says nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params {
    pub number: String,
    pub name: String,
    pub street: String,
    pub city: String,
}

fn params(book: &Book) -> Params {
    rows(book, "t_params")
        .next()
        .map(|row| Params {
            number: text(row.get("comp_id")),
            name: text(row.get("comp_name")),
            street: text(row.get("comp_street")),
            city: text(row.get("comp_city")),
        })
        .unwrap_or_default()
}

/// What the ledger holds, counted before anything is refused for its voucher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Rows of `t_acc` per value of its `year` column, zero rows included.
    pub years: BTreeMap<i64, usize>,
    /// Runs of rows that closed with debits equal to credits.
    pub vouchers: usize,
    /// Rows after the last voucher that closed.
    pub open_rows: usize,
    /// In agorot, as are the credits.
    pub debit: i128,
    pub credit: i128,
    pub accounts: BTreeSet<u32>,
}

/// One ledger row with a positive amount.
struct Movement {
    id: i64,
    year: i64,
    month: i64,
    number_in_account: i64,
    date: NaiveDate,
    reference: String,
    description: String,
    line: JournalLine,
}

pub fn map(book: &Book) -> Reading {
    let mut mapper = Mapper {
        book,
        batch: ImportBatch {
            source: source(book),
            distinct_cards: true,
            ..ImportBatch::default()
        },
        issues: Vec::new(),
        zero_rows: 0,
        summary: Summary::default(),
    };
    for row in rows(book, "t_acc") {
        let year = integer(row.get("year")).unwrap_or(0);
        *mapper.summary.years.entry(year).or_default() += 1;
    }
    if mapper.has_required_columns() {
        let known_sort_codes = mapper.sort_codes();
        let accounts = mapper.accounts(&known_sort_codes);
        mapper.entries(&accounts);
        mapper.documents();
    }
    Reading {
        batch: mapper.batch,
        issues: mapper.issues,
        zero_rows: mapper.zero_rows,
        summary: mapper.summary,
        params: params(book),
    }
}

fn source(book: &Book) -> Source {
    let business = params(book).number;
    let mut digest = Digest::default();
    for (name, table) in book.tables() {
        digest.add(name);
        for row in table.rows() {
            for (column, value) in row.values() {
                digest.add(column);
                digest.add(&format!("{value:?}"));
            }
            digest.add("");
        }
    }
    Source {
        system: format!("sa12-{business}"),
        fingerprint: digest.hex(),
    }
}

fn rows<'a>(book: &'a Book, table: &str) -> impl Iterator<Item = sa12::Row<'a>> {
    book.table(table).into_iter().flat_map(sa12::Table::rows)
}

/// The value times `10^places`, when that is a whole number. NULL is zero.
fn scaled(value: Option<&Value>, places: u32) -> Option<i64> {
    let (units, stored) = match value {
        None => (0, 0),
        Some(_) => decimal(value)?,
    };
    let units = if stored <= places {
        units.checked_mul(10_i128.checked_pow(places - stored)?)?
    } else {
        let divisor = 10_i128.checked_pow(stored - places)?;
        (units % divisor == 0).then_some(units / divisor)?
    };
    i64::try_from(units).ok()
}

fn integer(value: Option<&Value>) -> Option<i64> {
    scaled(value, 0)
}

/// An account number as the source has it, zero included. NULL is none.
fn account_number(value: Option<&Value>) -> Option<u32> {
    value?;
    integer(value).and_then(|number| u32::try_from(number).ok())
}

/// A positive whole number that fits a code of the book.
fn code(value: Option<&Value>) -> Option<u32> {
    integer(value)
        .and_then(|number| u32::try_from(number).ok())
        .filter(|&number| number > 0)
}

/// Text as it is, a number in digits. Zero and NULL are no text.
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Text(text)) => text.trim().to_owned(),
        other => integer(other)
            .filter(|&number| number != 0)
            .map_or_else(String::new, |number| number.to_string()),
    }
}

/// A number as its digits and the count of decimal places.
fn decimal(value: Option<&Value>) -> Option<(i128, u32)> {
    match value? {
        Value::Integer(number) => Some((i128::from(*number), 0)),
        Value::Decimal(number) => Some((number.units, number.places)),
        _ => None,
    }
}

/// The deductible VAT of a sort code in basis points: the rate in percent times the
/// recognised share in percent.
fn deductible_rate(rate: Option<&Value>, share: Option<&Value>) -> Option<u32> {
    let (rate, rate_places) = decimal(rate)?;
    let (share, share_places) = decimal(share)?;
    let divisor = 10_i128.checked_pow(rate_places + share_places)?;
    let product = rate.checked_mul(share)?.checked_add(divisor / 2)?;
    u32::try_from(product / divisor).ok()
}

fn vat_class(mam_code: i64) -> Option<VatClass> {
    match mam_code {
        1 => Some(VatClass::ExemptSales),
        // 9 is a transaction reported for VAT only.
        2 | 9 => Some(VatClass::TaxableSales),
        3 => Some(VatClass::EquipmentInput),
        4 => Some(VatClass::Input),
        // 7 stays out of the report, 8 is not liable.
        7 | 8 => Some(VatClass::Outside),
        _ => None,
    }
}

struct Mapper<'a> {
    book: &'a Book,
    batch: ImportBatch,
    issues: Vec<Issue>,
    zero_rows: usize,
    summary: Summary,
}

impl<'a> Mapper<'a> {
    fn issue(
        &mut self,
        section: Section,
        key: &str,
        severity: Severity,
        message: impl Into<String>,
    ) {
        self.issues.push(Issue {
            section,
            key: key.to_owned(),
            severity,
            message: message.into(),
        });
    }

    fn block(&mut self, section: Section, key: &str, message: impl Into<String>) {
        self.issue(section, key, Severity::Blocking, message);
    }

    fn warn(&mut self, section: Section, key: &str, message: impl Into<String>) {
        self.issue(section, key, Severity::Warning, message);
    }

    fn has_required_columns(&mut self) -> bool {
        for (name, columns) in REQUIRED {
            let found = self.book.table(name).map(sa12::Table::columns);
            let Some(found) = found else {
                self.block(Section::Source, name, format!("הטבלה {name} חסרה בקובץ"));
                continue;
            };
            for &column in columns {
                if !found.iter().any(|known| known == column) {
                    let message = format!("בטבלה {name} חסרה העמודה {column}");
                    self.block(Section::Source, name, message);
                }
            }
        }
        self.issues.is_empty()
    }

    /// Returns every sort code the source lists, mapped or not.
    fn sort_codes(&mut self) -> HashSet<u32> {
        let vat_codes: HashSet<i64> = rows(self.book, "t_mamcode")
            .filter_map(|row| integer(row.get("mam_code")))
            .collect();
        let mut known = HashSet::new();
        for row in rows(self.book, "t_sort_code") {
            let key = text(row.get("sort_code"));
            let number = code(row.get("sort_code")).unwrap_or(0);
            known.insert(number);
            let mam_code = integer(row.get("mam_code")).unwrap_or(0);
            let class = vat_class(mam_code).filter(|_| vat_codes.contains(&mam_code));
            let Some(class) = class else {
                let message = format!("קוד מע\"מ לא מוכר בקוד מיון {key}: {mam_code}");
                self.block(Section::SortCode, &key, message);
                continue;
            };
            let vat_rate = if class.is_taxed() {
                let share = row.get("mam_rate");
                // Nothing recognised needs no rate.
                match share.and_then(|_| {
                    if integer(share) == Some(0) {
                        Some(0)
                    } else {
                        deductible_rate(row.get("dec4"), share)
                    }
                }) {
                    Some(rate) => rate,
                    None => {
                        let message = format!("חסר שיעור מע\"מ בקוד מיון {key}");
                        self.block(Section::SortCode, &key, message);
                        continue;
                    }
                }
            } else {
                0
            };
            self.batch.sort_codes.push(Row {
                key,
                value: SortCode {
                    code: number,
                    name: text(row.get("sort_code_name")),
                    class,
                    vat_rate,
                },
            });
        }
        known
    }

    /// The accounts and the cards, returning the book code of each account number.
    fn accounts(&mut self, sort_codes: &HashSet<u32>) -> HashMap<u32, u32> {
        let banks: HashSet<u32> = rows(self.book, "t_bank_account")
            .filter_map(|row| code(row.get("cust_id")))
            .collect();
        let vat_codes: HashSet<u32> = rows(self.book, "t_mamcode")
            .filter_map(|row| code(row.get("mam_code")))
            .collect();
        // Debit minus credit, for the cards whose range does not say what they are.
        let mut balances = BTreeMap::<u32, i128>::new();
        // Accounts with an amount in the ledger. A row without one is dropped.
        let mut used = HashSet::new();
        for row in rows(self.book, "t_acc") {
            let Some(account) = account_number(row.get("cust_id")) else {
                continue;
            };
            let amount = |column| i128::from(scaled(row.get(column), 2).unwrap_or(0));
            let (debit, credit) = (amount("schum_hova"), amount("schum_zchut"));
            if debit != 0 || credit != 0 {
                used.insert(account);
            }
            *balances.entry(account).or_default() += debit - credit;
        }
        let taken: HashSet<u32> = rows(self.book, "t_customers")
            .filter_map(|row| code(row.get("cust_id")))
            .collect();

        let mut accounts = HashMap::new();
        for row in rows(self.book, "t_customers") {
            let mut name = format!(
                "{} {}",
                text(row.get("cust_lname")),
                text(row.get("cust_fname"))
            )
            .trim()
            .to_owned();
            let source = account_number(row.get("cust_id"));
            let in_use = source.is_some_and(|found| used.contains(&found));
            // The program keeps an empty card number 0 as a template for new cards.
            if code(row.get("cust_id")).is_none() && name.is_empty() && !in_use {
                continue;
            }
            let mut key = text(row.get("cust_id"));
            let mut number = code(row.get("cust_id")).unwrap_or(0);
            if source == Some(0) && in_use {
                key = "0".to_owned();
                number = (1..=ZERO_ACCOUNT_CODE)
                    .rev()
                    .find(|free| !taken.contains(free))
                    .unwrap_or(0);
                let message = format!(
                    "התנועות משתמשות בחשבון 0, שאינו קיים בספר. הוא נקלט כחשבון {number}. יש לבדוק"
                );
                self.warn(Section::Account, &key, message);
            }
            if let Some(source) = source {
                accounts.insert(source, number);
            }
            let nameless = name.is_empty() && in_use;
            if nameless {
                name = format!("חשבון {key}");
                let message = format!("לחשבון {key} אין שם בכרטיס, ונקלט בשם \"{name}\". יש לבדוק");
                self.warn(Section::Account, &key, message);
            }
            let range = integer(row.get("cartis_code_id")).unwrap_or(-1);
            let kind = match range {
                1..=19 => AccountType::Asset,
                20..=39 => AccountType::Liability,
                40 => AccountType::Income,
                41..=45 => AccountType::Expense,
                61 => AccountType::Asset,
                99 if banks.contains(&number) => AccountType::Asset,
                99 => AccountType::Equity,
                _ => {
                    let debit = source
                        .and_then(|found| balances.get(&found))
                        .is_none_or(|&net| net >= 0);
                    let kind = if debit {
                        AccountType::Asset
                    } else {
                        AccountType::Liability
                    };
                    let message = format!(
                        "סוג הכרטיס {range} אינו קובע את סוג החשבון, ונקבע לפי היתרה: {}. יש לבדוק",
                        kind.label()
                    );
                    self.warn(Section::Account, &key, message);
                    kind
                }
            };
            let sort_code = code(row.get("sort_code"));
            if let Some(unknown) = sort_code.filter(|found| !sort_codes.contains(found)) {
                let message = format!("קוד מיון לא מוכר בחשבון: {unknown}");
                self.block(Section::Account, &key, message);
            }
            let vat_code = code(row.get("mam_code"));
            if let Some(unknown) = vat_code.filter(|found| !vat_codes.contains(found)) {
                let message = format!("קוד מע\"מ לא מוכר בחשבון: {unknown}");
                self.block(Section::Account, &key, message);
            }
            self.batch.accounts.push(Row {
                key: key.clone(),
                value: Account {
                    code: number,
                    name: name.clone(),
                    side: kind.normal_side(),
                    kind,
                    sort_code,
                    vat_code,
                    report_section: String::new(),
                },
            });
            // A card with no name stands for no customer or supplier.
            if nameless {
                continue;
            }
            let card = match range {
                1..=19 => CardKind::Customer,
                20..=39 => CardKind::Supplier,
                _ => continue,
            };
            self.card(&row, key, number, name, card);
        }
        accounts
    }

    fn card(
        &mut self,
        row: &sa12::Row<'_>,
        key: String,
        account: u32,
        name: String,
        kind: CardKind,
    ) {
        let mut tax_number = text(row.get("id_number"));
        if tax_number.is_empty() {
            tax_number = text(row.get("osek_num"));
        }
        let tax_id = (!tax_number.is_empty())
            .then(|| TaxId::from_source(&format!("{tax_number:0>9}")))
            .and_then(|parsed| {
                parsed
                    .map_err(|err| {
                        let message = format!("{err}: {tax_number}. הכרטיס נקלט בלעדיו");
                        self.warn(Section::Customer, &key, message);
                    })
                    .ok()
            });
        let withholding = scaled(row.get("nmb_rate"), 2)
            .and_then(|rate| u16::try_from(rate).ok())
            .and_then(|rate| WithholdingRate::from_hundredths(rate).ok())
            .unwrap_or_else(|| {
                self.warn(Section::Customer, &key, "אחוז הניכוי במקור לא תקין");
                WithholdingRate::default()
            });
        let payment_days = integer(row.get("pymnt_trm"))
            .and_then(|days| u16::try_from(days).ok())
            .unwrap_or_else(|| {
                self.warn(Section::Customer, &key, "ימי התשלום לא תקינים");
                0
            });
        // A supplier card has no ledger account of its own to point at.
        if kind == CardKind::Customer {
            self.batch.customer_accounts.push(Row {
                key: key.clone(),
                value: ImportCustomerAccount {
                    customer: key.clone(),
                    account,
                },
            });
        }
        self.batch.customers.push(Row {
            key,
            value: Customer {
                name,
                kind,
                tax_id,
                address: text(row.get("street1")),
                city: text(row.get("city1")),
                contact: text(row.get("contact1")),
                phone: String::new(),
                email: String::new(),
                payment_days,
                withholding,
                active: true,
                vat_dealer: None,
            },
        });
    }

    fn movement(&mut self, row: &sa12::Row<'_>, accounts: &HashMap<u32, u32>) -> Option<Movement> {
        let key = text(row.get("record_id"));
        let Some(id) = integer(row.get("record_id")).filter(|&id| id > 0) else {
            self.block(Section::Entry, &key, "מספר הרשומה אינו תקין");
            return None;
        };
        let (mut side, column, other) = match integer(row.get("acc_code")) {
            Some(1) => (Side::Debit, "schum_hova", "schum_zchut"),
            Some(2) => (Side::Credit, "schum_zchut", "schum_hova"),
            _ => {
                self.block(Section::Entry, &key, "סימן חובה/זכות אינו 1 או 2");
                return None;
            }
        };
        let Some(amount) = scaled(row.get(column), 2) else {
            self.block(Section::Entry, &key, "הסכום אינו מספר שלם של אגורות");
            return None;
        };
        if scaled(row.get(other), 2) != Some(0) {
            self.block(Section::Entry, &key, "סכום בצד שאינו צד השורה");
            return None;
        }
        if amount == 0 {
            self.zero_rows += 1;
            return None;
        }
        // A reversal written as a negative amount is the same line on the other side.
        if amount < 0 {
            side = match side {
                Side::Debit => Side::Credit,
                Side::Credit => Side::Debit,
            };
        }
        let Some(Value::Date(date)) = row.get("asmchta_date") else {
            self.block(Section::Entry, &key, "חסר תאריך ערך");
            return None;
        };
        let date = date.date();
        let source = account_number(row.get("cust_id"));
        let account = source.and_then(|found| accounts.get(&found).copied());
        if account.is_none() {
            let shown = source.map_or_else(|| text(row.get("cust_id")), |found| found.to_string());
            let message = format!("התנועה מפנה לחשבון שאינו בקובץ: {shown}");
            self.block(Section::Entry, &key, message);
        }
        let account = account.unwrap_or(0);
        let second_reference = text(row.get("asmacta2"));
        Some(Movement {
            id,
            year: integer(row.get("year")).unwrap_or(0),
            month: integer(row.get("month")).unwrap_or(0),
            number_in_account: integer(row.get("line")).unwrap_or(0),
            date,
            reference: text(row.get("asmacta1")),
            description: text(row.get("pratim")),
            line: JournalLine {
                account,
                side,
                amount: amount.saturating_abs(),
                project: None,
                value_date: Some(date),
                second_reference: (!second_reference.is_empty()).then_some(second_reference),
                sort_code: code(row.get("sort_code")),
            },
        })
    }

    /// A voucher is a run of rows, in record order, that closes when its debits equal its
    /// credits.
    fn entries(&mut self, accounts: &HashMap<u32, u32>) {
        let mut movements: Vec<Movement> = rows(self.book, "t_acc")
            .filter_map(|row| self.movement(&row, accounts))
            .collect();
        movements.sort_by_key(|movement| movement.id);
        let mut voucher = Vec::new();
        let mut balance = 0_i128;
        for movement in movements {
            let amount = i128::from(movement.line.amount);
            self.summary.accounts.insert(movement.line.account);
            balance += match movement.line.side {
                Side::Debit => {
                    self.summary.debit += amount;
                    amount
                }
                Side::Credit => {
                    self.summary.credit += amount;
                    -amount
                }
            };
            voucher.push(movement);
            if balance == 0 {
                self.summary.vouchers += 1;
                self.voucher(std::mem::take(&mut voucher), 0);
            }
        }
        if !voucher.is_empty() {
            self.summary.open_rows = voucher.len();
            self.voucher(voucher, balance);
        }
    }

    fn voucher(&mut self, movements: Vec<Movement>, balance: i128) {
        let Some(first) = movements.first() else {
            return;
        };
        let key = first.id.to_string();
        if movements.len() < 2 {
            self.block(Section::Entry, &key, "בפקודה פחות משתי שורות");
            return;
        }
        if balance != 0 {
            let message = format!("הפקודה אינה מאוזנת. הפרש באגורות: {balance}");
            self.block(Section::Entry, &key, message);
            return;
        }
        let months: BTreeSet<(i64, i64)> = movements
            .iter()
            .map(|movement| (movement.year, movement.month))
            .collect();
        if months.len() > 1 {
            self.block(Section::Entry, &key, "שורות הפקודה בחודשים שונים");
            return;
        }
        let dates: BTreeSet<NaiveDate> = movements.iter().map(|movement| movement.date).collect();
        let (date, latest) = (
            dates.first().copied().unwrap_or(first.date),
            dates.last().copied().unwrap_or(first.date),
        );
        // Source references repeat, so the record number of the first row tells entries apart.
        let Ok(number) = u32::try_from(first.id) else {
            self.block(Section::Entry, &key, "מספר הרשומה אינו תקין");
            return;
        };
        let first_text = |pick: fn(&Movement) -> &String| {
            movements
                .iter()
                .map(pick)
                .find(|text| !text.is_empty())
                .cloned()
        };
        let reference = first_text(|movement| &movement.reference).unwrap_or_else(|| {
            format!(
                "{}-{:02}-{}",
                first.year, first.month, first.number_in_account
            )
        });
        let description = first_text(|movement| &movement.description).unwrap_or_default();
        // Instalment, accrual and prepaid entries date their rows apart, even across months.
        if date != latest {
            let shown: Vec<String> = dates
                .iter()
                .map(|date| date.format("%d/%m/%Y").to_string())
                .collect();
            let message = format!(
                "שורות הפקודה בתאריכים שונים: {}. הפקודה נקלטת בתאריך המוקדם",
                shown.join(", ")
            );
            self.warn(Section::Entry, &key, message);
        }
        self.batch.entries.push(Row {
            key,
            value: JournalEntry {
                date,
                reference,
                number,
                description,
                status: EntryStatus::Open,
                lines: movements
                    .into_iter()
                    .map(|movement| movement.line)
                    .collect(),
            },
        });
    }

    fn documents(&mut self) {
        for name in DOCUMENT_TABLES {
            if self.book.table(name).is_some_and(|table| !table.is_empty()) {
                let message = format!("המסמכים שבטבלה {name} אינם נקלטים מספר חשבונות זה");
                self.warn(Section::Document, name, message);
            }
        }
    }
}
