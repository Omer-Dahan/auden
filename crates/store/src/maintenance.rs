//! The maintenance menu (תחזוקה): exchange with other programs and computers, copying cards
//! between businesses, year transfer and database utilities. An import stores all of its
//! files or nothing, and leaves alone records the book already has.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use auden_core::account::Account;
use auden_core::business::BusinessNumber;
use auden_core::customer::Customer;
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine, parse_quantity};
use auden_core::item::Item;
use auden_core::journal::{JournalEntry, JournalLine, parse_date};
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::opening::{Balances, year_start};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_core::report::Period;
use auden_core::text_file::{self, Record, Table};
use chrono::NaiveDate;

use crate::backup::{FileKind, open_checked, restore, restore_business};
use crate::document::Pricing;
use crate::private_file::create_private;
use crate::{BookDb, BusinessDb, PostOutcome, StoreError, journal};

const ACCOUNTS: &str = "accounts.csv";
const CARDS: &str = "cards.csv";
const ITEMS: &str = "items.csv";
const JOURNAL: &str = "journal.csv";

const ACCOUNT_HEADER: [&str; 7] = [
    "code",
    "name",
    "type",
    "side",
    "sort_code",
    "vat_code",
    "section",
];
const CARD_HEADER: [&str; 12] = [
    "name",
    "type",
    "tax_id",
    "address",
    "city",
    "contact",
    "phone",
    "email",
    "payment_days",
    "withholding",
    "active",
    "vat_dealer",
];
const ITEM_HEADER: [&str; 9] = [
    "number",
    "name",
    "part_number",
    "unit",
    "cost",
    "price",
    "vat_code",
    "group",
    "active",
];
const JOURNAL_HEADER: [&str; 9] = [
    "reference",
    "number",
    "date",
    "description",
    "status",
    "account",
    "side",
    "amount",
    "project",
];

/// How many records an import or a transfer stored, and how many were there already.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Imported {
    pub added: usize,
    pub skipped: usize,
}

impl Imported {
    fn count(&mut self, added: bool) {
        if added {
            self.added += 1;
        } else {
            self.skipped += 1;
        }
    }
}

/// The result of importing a directory written for another program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForeignImport {
    pub accounts: Imported,
    pub cards: Imported,
    pub items: Imported,
    pub entries: Imported,
}

impl BookDb {
    /// Writes the chart of accounts, the cards, the items and the journal into `dir`. Nothing
    /// is written over.
    pub fn export_foreign(&self, dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
        let files = [
            (ACCOUNTS, self.accounts_text()?),
            (CARDS, self.cards_text()?),
            (ITEMS, self.items_text()?),
            (JOURNAL, self.journal_text()?),
        ];
        std::fs::create_dir_all(dir)?;
        let paths: Vec<PathBuf> = files.iter().map(|(name, _)| dir.join(name)).collect();
        if let Some(taken) = paths.iter().find(|path| path.exists()) {
            return Err(StoreError::TargetExists(taken.clone()));
        }
        for (path, (_, text)) in paths.iter().zip(&files) {
            create_private(path)?.write_all(text.as_bytes())?;
        }
        Ok(paths)
    }

    /// Reads whichever of the four exported files `dir` holds.
    pub fn import_foreign(&self, dir: &Path) -> Result<ForeignImport, StoreError> {
        let read = |name: &str| -> Result<Option<Table>, StoreError> {
            let path = dir.join(name);
            path.is_file().then(|| read_table(&path)).transpose()
        };
        let [accounts, cards, items, journal] =
            [read(ACCOUNTS)?, read(CARDS)?, read(ITEMS)?, read(JOURNAL)?];
        if accounts.is_none() && cards.is_none() && items.is_none() && journal.is_none() {
            return Err(StoreError::FileNotFound(dir.join(ACCOUNTS)));
        }
        let tx = self.write()?;
        let mut done = ForeignImport::default();
        if let Some(table) = accounts {
            done.accounts = self.load_accounts(&table)?;
        }
        if let Some(table) = cards {
            done.cards = self.load_cards(&table)?;
        }
        if let Some(table) = items {
            done.items = self.load_items(&table)?;
        }
        if let Some(table) = journal {
            done.entries = self.load_journal(&table)?;
        }
        for (what, imported) in [
            ("accounts", done.accounts),
            ("cards", done.cards),
            ("items", done.items),
            ("journal", done.entries),
        ] {
            self.audit_import(&tx, what, &dir.display().to_string(), imported)?;
        }
        tx.commit()?;
        Ok(done)
    }

    /// An import that added nothing changed nothing, and leaves no row.
    fn audit_import(
        &self,
        conn: &rusqlite::Connection,
        what: &str,
        from: &str,
        done: Imported,
    ) -> Result<(), StoreError> {
        if done.added == 0 {
            return Ok(());
        }
        let subject = format!(
            "{what} from {from}: added {}, skipped {}",
            done.added, done.skipped
        );
        self.audit(conn, "import", &subject)
    }

    /// Account cards from a text file with the columns `code`, `name` and `type`, and
    /// optionally `side`, `sort_code`, `vat_code` and `section`.
    pub fn import_accounts_file(&self, file: &Path) -> Result<Imported, StoreError> {
        let table = read_table(file)?;
        let tx = self.write()?;
        let done = self.load_accounts(&table)?;
        self.audit_import(&tx, "accounts", &file.display().to_string(), done)?;
        tx.commit()?;
        Ok(done)
    }

    /// Item cards from a text file with the columns `number` and `name`, and optionally the
    /// rest of the exported ones. A group is named, and created when new.
    pub fn import_items_file(&self, file: &Path) -> Result<Imported, StoreError> {
        let table = read_table(file)?;
        let tx = self.write()?;
        let done = self.load_items(&table)?;
        self.audit_import(&tx, "items", &file.display().to_string(), done)?;
        tx.commit()?;
        Ok(done)
    }

    /// Issues the documents of another program under their own numbers. Each row is one line,
    /// and rows of the same `kind` and `number` make one document. The columns are `kind`,
    /// `number`, `date`, `customer` (ID number or exact name), `description`, `quantity`,
    /// `unit_price` and `total`, the document's total with VAT, which must agree with the
    /// book's VAT rate. A document the book has with the same content is skipped.
    pub fn import_documents_file(&self, file: &Path) -> Result<Imported, StoreError> {
        let table = read_table(file)?;
        let columns = [
            table.column("kind")?,
            table.column("number")?,
            table.column("date")?,
            table.column("customer")?,
            table.column("description")?,
            table.column("quantity")?,
            table.column("unit_price")?,
            table.column("total")?,
        ];
        let [
            kind,
            number,
            date,
            customer,
            description,
            quantity,
            price,
            total,
        ] = columns;
        let tx = self.write()?;
        let mut documents: Vec<(usize, u32, i64, DocumentContent)> = Vec::new();
        for record in &table.records {
            at(record, || {
                let kind: DocumentKind = record.get(kind).trim().parse()?;
                let number = parse_number(record.get(number))?;
                let line = DocumentLine {
                    item: None,
                    description: record.get(description).to_owned(),
                    quantity: parse_quantity(record.get(quantity))?,
                    unit_price: parse_agorot(record.get(price))?,
                    sort_code: None,
                    project: None,
                };
                let found = documents
                    .iter_mut()
                    .find(|(_, n, _, content)| *n == number && content.kind == kind);
                if let Some((.., content)) = found {
                    content.lines.push(line);
                    return Ok(());
                }
                let content = DocumentContent {
                    kind,
                    date: parse_date(record.get(date))?,
                    due: None,
                    customer: self.customer_named(record.get(customer))?,
                    notes: table.optional(record, "notes").to_owned(),
                    lines: vec![line],
                };
                let total = parse_agorot(record.get(total))?;
                documents.push((record.line, number, total, content));
                Ok(())
            })?;
        }
        // In number order, so that the counter only moves forward.
        documents.sort_by_key(|&(_, number, ..)| number);
        let mut done = Imported::default();
        for (line, number, total, content) in documents {
            let added = self
                .import_document(&tx, number, total, &content)
                .map_err(|err| StoreError::ImportRow(line, Box::new(err)))?;
            done.count(added);
        }
        self.audit_import(&tx, "documents", &file.display().to_string(), done)?;
        tx.commit()?;
        Ok(done)
    }

    fn import_document(
        &self,
        conn: &rusqlite::Connection,
        number: u32,
        total: i64,
        content: &DocumentContent,
    ) -> Result<bool, StoreError> {
        match self.find_document(content.kind, number) {
            Ok(stored)
                if stored.content.date == content.date
                    && stored.content.customer == content.customer
                    && stored.totals.total == total =>
            {
                return Ok(false);
            }
            Ok(_) => return Err(StoreError::NumberTaken(content.kind.label(), number)),
            Err(StoreError::DocumentNumberNotFound(..)) => {}
            Err(err) => return Err(err),
        }
        let id = self.insert_draft(conn, content)?;
        let issued = self.issue_numbered(conn, id, Pricing::BookRate, Some(number))?;
        if issued.totals.total != total {
            return Err(StoreError::TotalMismatch {
                file: format_agorot(total),
                book: format_agorot(issued.totals.total),
            });
        }
        Ok(true)
    }

    /// Stores the receipts of another program under their own numbers. Each row is one
    /// payment, and rows of the same `number` make one receipt. The columns are `number`,
    /// `date`, `customer`, `method` (cash, cheque, transfer or card) and `amount`, and for a
    /// cheque `bank`, `branch`, `cheque_number` and `due_date`. No document is closed by them.
    pub fn import_receipts_file(&self, file: &Path) -> Result<Imported, StoreError> {
        let table = read_table(file)?;
        let columns = [
            table.column("number")?,
            table.column("date")?,
            table.column("customer")?,
            table.column("method")?,
            table.column("amount")?,
        ];
        let [number, date, customer, method, amount] = columns;
        let tx = self.write()?;
        let mut receipts: Vec<(usize, u32, ReceiptContent)> = Vec::new();
        for record in &table.records {
            at(record, || {
                let number = parse_number(record.get(number))?;
                let method = match record.get(method).trim() {
                    "cash" => PaymentMethod::Cash,
                    "transfer" => PaymentMethod::BankTransfer,
                    "card" => PaymentMethod::CreditCard,
                    "cheque" => PaymentMethod::Cheque(Cheque {
                        bank: parse_number(table.optional(record, "bank"))?,
                        branch: parse_number(table.optional(record, "branch"))?,
                        number: parse_number(table.optional(record, "cheque_number"))?,
                        due: parse_date(table.optional(record, "due_date"))?,
                    }),
                    other => return Err(StoreError::ImportValue(other.to_owned())),
                };
                let payment = Payment {
                    method,
                    amount: parse_agorot(record.get(amount))?,
                };
                if let Some((.., content)) = receipts.iter_mut().find(|(_, n, _)| *n == number) {
                    content.payments.push(payment);
                    return Ok(());
                }
                let content = ReceiptContent {
                    date: parse_date(record.get(date))?,
                    customer: self.customer_named(record.get(customer))?,
                    notes: table.optional(record, "notes").to_owned(),
                    payments: vec![payment],
                };
                receipts.push((record.line, number, content));
                Ok(())
            })?;
        }
        receipts.sort_by_key(|&(_, number, _)| number);
        let mut done = Imported::default();
        for (line, number, content) in receipts {
            let added = self
                .import_receipt(&tx, number, &content)
                .map_err(|err| StoreError::ImportRow(line, Box::new(err)))?;
            done.count(added);
        }
        self.audit_import(&tx, "receipts", &file.display().to_string(), done)?;
        tx.commit()?;
        Ok(done)
    }

    fn import_receipt(
        &self,
        conn: &rusqlite::Connection,
        number: u32,
        content: &ReceiptContent,
    ) -> Result<bool, StoreError> {
        match self.receipt(number) {
            Ok(stored)
                if stored.content.date == content.date
                    && stored.content.customer == content.customer
                    && stored.content.payments == content.payments =>
            {
                Ok(false)
            }
            Ok(_) => Err(StoreError::NumberTaken("קבלה", number)),
            Err(StoreError::ReceiptNotFound(_)) => {
                self.insert_receipt(conn, content, &[], None, Some(number))?;
                Ok(true)
            }
            Err(err) => Err(err),
        }
    }

    /// The card with this ID number, or else the only one with exactly this name.
    fn customer_named(&self, text: &str) -> Result<i64, StoreError> {
        let text = text.trim();
        let cards = self.list_customers()?;
        let tax_id = text.parse::<auden_core::customer::TaxId>().ok();
        let by_id = cards
            .iter()
            .filter(|card| tax_id.is_some() && card.customer.tax_id == tax_id);
        let mut found: Vec<i64> = by_id.map(|card| card.id).collect();
        if found.is_empty() {
            found = cards
                .iter()
                .filter(|card| card.customer.name == text)
                .map(|card| card.id)
                .collect();
        }
        match found[..] {
            [id] => Ok(id),
            _ => Err(StoreError::CustomerByName(text.to_owned())),
        }
    }

    /// Copies the accounts and the customer and supplier cards of `source`.
    pub fn copy_cards_from(&self, source: &BookDb) -> Result<(Imported, Imported), StoreError> {
        let accounts = Table::parse(&source.accounts_text()?)?;
        let cards = Table::parse(&source.cards_text()?)?;
        let tx = self.write()?;
        let done = (self.load_accounts(&accounts)?, self.load_cards(&cards)?);
        self.audit_import(&tx, "accounts", "another business", done.0)?;
        self.audit_import(&tx, "cards", "another business", done.1)?;
        tx.commit()?;
        Ok(done)
    }

    /// Copies the item cards of `source` with their groups.
    pub fn copy_items_from(&self, source: &BookDb) -> Result<Imported, StoreError> {
        let items = Table::parse(&source.items_text()?)?;
        let tx = self.write()?;
        let done = self.load_items(&items)?;
        self.audit_import(&tx, "items", "another business", done)?;
        tx.commit()?;
        Ok(done)
    }

    /// Closes the year and returns the balances that open the next one.
    pub fn transfer_year(&self, year: i32, profit_account: u32) -> Result<Balances, StoreError> {
        self.close_year(year, profit_account)?;
        let month = self.profile()?.fiscal_start_month;
        let start = year_start(year.saturating_add(1), month)?;
        let (mut balances, _) = self.brought_forward(Period::new(start, start)?)?;
        balances.retain(|_, balance| *balance != 0);
        Ok(balances)
    }

    /// What the database engine finds wrong with the book, nothing when it is sound.
    pub fn check_database(&self) -> Result<Vec<String>, StoreError> {
        let mut problems = Vec::new();
        let mut statement = self.connection().prepare("PRAGMA integrity_check")?;
        for row in statement.query_map([], |row| row.get::<_, String>(0))? {
            let row = row?;
            if row != "ok" {
                problems.push(row);
            }
        }
        let mut statement = self.connection().prepare("PRAGMA foreign_key_check")?;
        for table in statement.query_map([], |row| row.get::<_, String>(0))? {
            problems.push(format!("רשומה יתומה בטבלה {}", table?));
        }
        Ok(problems)
    }

    /// Rewrites the book file without the space deleted records left.
    pub fn compact_database(&self) -> Result<(), StoreError> {
        self.connection().execute_batch("VACUUM")?;
        Ok(())
    }

    fn accounts_text(&self) -> Result<String, StoreError> {
        let rows: Vec<_> = self
            .list_accounts()?
            .into_iter()
            .map(|account| {
                [
                    account.code.to_string(),
                    account.name,
                    account.kind.code().to_owned(),
                    account.side.code().to_owned(),
                    optional(account.sort_code),
                    optional(account.vat_code),
                    account.report_section,
                ]
            })
            .collect();
        Ok(text_file::write(ACCOUNT_HEADER, &rows))
    }

    fn cards_text(&self) -> Result<String, StoreError> {
        let mut cards = self.list_customers()?;
        cards.sort_by_key(|card| card.id);
        let rows: Vec<_> = cards
            .into_iter()
            .map(|card| {
                let c = card.customer;
                [
                    c.name,
                    c.kind.code().to_owned(),
                    c.tax_id
                        .map_or_else(String::new, |id| id.as_str().to_owned()),
                    c.address,
                    c.city,
                    c.contact,
                    c.phone,
                    c.email,
                    c.payment_days.to_string(),
                    c.withholding.to_string(),
                    flag(c.active),
                    c.vat_dealer.map_or_else(String::new, flag),
                ]
            })
            .collect();
        Ok(text_file::write(CARD_HEADER, &rows))
    }

    fn items_text(&self) -> Result<String, StoreError> {
        let groups: HashMap<u32, String> = self
            .list_item_groups()?
            .into_iter()
            .map(|group| (group.id, group.name))
            .collect();
        let rows: Vec<_> = self
            .search_items("")?
            .into_iter()
            .map(|item| {
                [
                    item.number.to_string(),
                    item.name,
                    item.part_number,
                    item.unit,
                    format_agorot(item.cost),
                    format_agorot(item.price),
                    optional(item.vat_code),
                    item.group
                        .and_then(|id| groups.get(&id).cloned())
                        .unwrap_or_default(),
                    flag(item.active),
                ]
            })
            .collect();
        Ok(text_file::write(ITEM_HEADER, &rows))
    }

    fn journal_text(&self) -> Result<String, StoreError> {
        let mut rows = Vec::new();
        // Dates are compared as text, so the bounds are four digit years.
        let bound =
            |year, month, day| NaiveDate::from_ymd_opt(year, month, day).expect("a constant date");
        for entry in self.list_entries(bound(0, 1, 1), bound(9999, 12, 31))? {
            for line in &entry.lines {
                rows.push([
                    entry.reference.clone(),
                    entry.number.to_string(),
                    entry.date.to_string(),
                    entry.description.clone(),
                    entry.status.code().to_owned(),
                    line.account.to_string(),
                    line.side.code().to_owned(),
                    format_agorot(line.amount),
                    optional(line.project),
                ]);
            }
        }
        Ok(text_file::write(JOURNAL_HEADER, &rows))
    }

    fn load_accounts(&self, table: &Table) -> Result<Imported, StoreError> {
        let code = table.column("code")?;
        let name = table.column("name")?;
        let kind = table.column("type")?;
        let mut done = Imported::default();
        for record in &table.records {
            at(record, || {
                let kind: auden_core::account::AccountType = record.get(kind).trim().parse()?;
                let side = match table.optional(record, "side").trim() {
                    "" => kind.normal_side(),
                    side => side.parse()?,
                };
                let account = Account {
                    code: parse_number(record.get(code))?,
                    name: record.get(name).to_owned(),
                    side,
                    kind,
                    sort_code: parse_optional(table.optional(record, "sort_code"))?,
                    vat_code: parse_optional(table.optional(record, "vat_code"))?,
                    report_section: table.optional(record, "section").to_owned(),
                };
                match self.add_account(&account) {
                    Ok(()) => done.count(true),
                    Err(StoreError::DuplicateAccount(_)) => done.count(false),
                    Err(err) => return Err(err),
                }
                Ok(())
            })?;
        }
        Ok(done)
    }

    /// A card is already there when its ID number is, or without one its name and type.
    fn load_cards(&self, table: &Table) -> Result<Imported, StoreError> {
        let name = table.column("name")?;
        let kind = table.column("type")?;
        let stored: Vec<Customer> = self
            .list_customers()?
            .into_iter()
            .map(|card| card.customer)
            .collect();
        let mut done = Imported::default();
        for record in &table.records {
            at(record, || {
                let text = |column| table.optional(record, column).to_owned();
                let customer = Customer {
                    name: record.get(name).trim().to_owned(),
                    kind: record.get(kind).trim().parse()?,
                    tax_id: match table.optional(record, "tax_id").trim() {
                        "" => None,
                        id => Some(id.parse()?),
                    },
                    address: text("address"),
                    city: text("city"),
                    contact: text("contact"),
                    phone: text("phone"),
                    email: text("email"),
                    payment_days: parse_optional(table.optional(record, "payment_days"))?
                        .unwrap_or(0),
                    withholding: match table.optional(record, "withholding").trim() {
                        "" => Default::default(),
                        rate => rate.parse()?,
                    },
                    active: parse_flag(table.optional(record, "active"))?,
                    vat_dealer: match table.optional(record, "vat_dealer").trim() {
                        "" => None,
                        dealer => Some(parse_flag(dealer)?),
                    },
                };
                let known = stored.iter().any(|card| match &customer.tax_id {
                    Some(_) => card.tax_id == customer.tax_id,
                    None => card.name == customer.name && card.kind == customer.kind,
                });
                if !known {
                    self.add_customer(&customer)?;
                }
                done.count(!known);
                Ok(())
            })?;
        }
        Ok(done)
    }

    fn load_items(&self, table: &Table) -> Result<Imported, StoreError> {
        let number = table.column("number")?;
        let name = table.column("name")?;
        let mut groups: HashMap<String, u32> = self
            .list_item_groups()?
            .into_iter()
            .map(|group| (group.name, group.id))
            .collect();
        let mut done = Imported::default();
        for record in &table.records {
            at(record, || {
                let amount = |column| match table.optional(record, column).trim() {
                    "" => Ok(0),
                    text => parse_agorot(text),
                };
                let number = parse_number(record.get(number))?;
                match self.find_item(number) {
                    Ok(_) => {
                        done.count(false);
                        return Ok(());
                    }
                    Err(StoreError::ItemNotFound(_)) => {}
                    Err(err) => return Err(err),
                }
                let group = match table.optional(record, "group").trim() {
                    "" => None,
                    name => Some(match groups.get(name) {
                        Some(&id) => id,
                        None => {
                            let id = self.add_item_group(name)?;
                            groups.insert(name.to_owned(), id);
                            id
                        }
                    }),
                };
                self.add_item(&Item {
                    number,
                    name: record.get(name).to_owned(),
                    part_number: table.optional(record, "part_number").to_owned(),
                    unit: table.optional(record, "unit").to_owned(),
                    cost: amount("cost")?,
                    price: amount("price")?,
                    vat_code: parse_optional(table.optional(record, "vat_code"))?,
                    group,
                    active: parse_flag(table.optional(record, "active"))?,
                })?;
                done.count(true);
                Ok(())
            })?;
        }
        Ok(done)
    }

    fn load_journal(&self, table: &Table) -> Result<Imported, StoreError> {
        let columns = [
            table.column("reference")?,
            table.column("number")?,
            table.column("date")?,
            table.column("description")?,
            table.column("status")?,
            table.column("account")?,
            table.column("side")?,
            table.column("amount")?,
        ];
        let [
            reference,
            number,
            date,
            description,
            status,
            account,
            side,
            amount,
        ] = columns;
        let mut entries: Vec<(usize, JournalEntry)> = Vec::new();
        let mut positions = HashMap::new();
        for record in &table.records {
            at(record, || {
                let key = (
                    record.get(reference).trim().to_owned(),
                    parse_number::<u32>(record.get(number))?,
                );
                let line = JournalLine {
                    account: parse_number(record.get(account))?,
                    side: record.get(side).trim().parse()?,
                    amount: parse_agorot(record.get(amount))?,
                    project: parse_optional(table.optional(record, "project"))?,
                    value_date: None,
                    second_reference: None,
                    sort_code: None,
                };
                let position = match positions.get(&key) {
                    Some(&position) => position,
                    None => {
                        entries.push((
                            record.line,
                            JournalEntry {
                                date: parse_date(record.get(date))?,
                                reference: key.0.clone(),
                                number: key.1,
                                description: record.get(description).to_owned(),
                                status: record.get(status).trim().parse()?,
                                lines: Vec::new(),
                            },
                        ));
                        positions.insert(key, entries.len() - 1);
                        entries.len() - 1
                    }
                };
                entries[position].1.lines.push(line);
                Ok(())
            })?;
        }
        let mut done = Imported::default();
        for (line, entry) in entries {
            let posted = entry
                .validate()
                .map_err(StoreError::from)
                .and_then(|()| journal::import_entry(self.connection(), &entry))
                .map_err(|err| StoreError::ImportRow(line, Box::new(err)))?;
            done.count(posted.outcome != PostOutcome::Unchanged);
        }
        Ok(done)
    }
}

impl BusinessDb {
    /// Brings a business from what another computer exported, a backup file or a folder of the
    /// old form: its registry line, when the business is new here, and its book. An existing
    /// book is never written over.
    pub fn import_business(&self, dir: &Path, number: &BusinessNumber) -> Result<(), StoreError> {
        if dir.is_file() {
            restore_business(dir, &self.path, Some(number), None)?;
            return Ok(());
        }
        let registry = dir.join("auden.db");
        if !registry.is_file() {
            return Err(StoreError::FileNotFound(registry));
        }
        // Only read: opening it the usual way would migrate and rewrite it.
        let source = BusinessDb {
            conn: open_checked(&registry, Some(FileKind::Registry))?,
            path: registry,
        };
        let business = source.find_business(number)?;
        let book = source.book_path(number)?;
        let known = match self.find_business(number) {
            Ok(_) => true,
            Err(StoreError::BusinessNotFound(_)) => false,
            Err(err) => return Err(err),
        };
        let books = self.path.parent().unwrap_or(&self.path).join("books");
        let target = if known {
            self.book_path(number)?
        } else {
            books.join(format!("{number}.auden.db"))
        };
        crate::create_data_dirs(&books)?;
        restore(&book, &target, Some(FileKind::Book))?;
        if !known {
            self.add_business(&business)?;
        }
        Ok(())
    }
}

fn read_table(path: &Path) -> Result<Table, StoreError> {
    if !path.is_file() {
        return Err(StoreError::FileNotFound(path.to_owned()));
    }
    let text = String::from_utf8(std::fs::read(path)?)
        .map_err(|_| StoreError::NotUtf8Text(path.to_owned()))?;
    Ok(Table::parse(&text)?)
}

/// Runs the work of one record, naming its line in the error.
fn at(record: &Record, work: impl FnOnce() -> Result<(), StoreError>) -> Result<(), StoreError> {
    work().map_err(|err| StoreError::ImportRow(record.line, Box::new(err)))
}

fn parse_number<T: std::str::FromStr>(text: &str) -> Result<T, StoreError> {
    text.trim()
        .parse()
        .map_err(|_| StoreError::ImportValue(text.to_owned()))
}

fn parse_optional<T: std::str::FromStr>(text: &str) -> Result<Option<T>, StoreError> {
    match text.trim() {
        "" => Ok(None),
        text => parse_number(text).map(Some),
    }
}

/// Empty means active, as in a file that has no such column.
fn parse_flag(text: &str) -> Result<bool, StoreError> {
    match text.trim() {
        "" | "1" => Ok(true),
        "0" => Ok(false),
        other => Err(StoreError::ImportValue(other.to_owned())),
    }
}

fn flag(value: bool) -> String {
    u8::from(value).to_string()
}

fn optional(value: Option<u32>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}
