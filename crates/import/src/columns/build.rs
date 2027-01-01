//! Turns the rows of a mapped table into the import batch. A row that cannot be read becomes a
//! blocking issue, so nothing is guessed.

use std::collections::{BTreeMap, BTreeSet};

use auden_core::account::{Account, AccountType};
use auden_core::bank::StatementEntry;
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::{DocumentKind, DocumentLine};
use auden_core::import::{ImportDocument, ImportOpening, ImportReceipt, Row};
use auden_core::item::Item;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::receipt::{Cheque, Payment, PaymentMethod};
use chrono::{Datelike, NaiveDate};

use super::*;
use crate::table::Row as SourceRow;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Identifies the file, such as a digest of its bytes.
    pub fingerprint: String,
    /// The year of opening balances, when no column says it.
    pub year: Option<i32>,
    /// In basis points. Used for documents whose total with VAT no column records.
    pub vat_rate: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Built {
    pub batch: ImportBatch,
    /// Rows of a bank statement, which are not part of the batch.
    pub statement: Vec<StatementEntry>,
    pub issues: Vec<Issue>,
    /// The source rows behind each row of the batch, by its key.
    pub origins: BTreeMap<(Section, String), Vec<u32>>,
}

type Read<T> = Result<T, String>;

struct Line<'a> {
    sheet: &'a Sheet,
    mapping: &'a ColumnMapping,
    at: usize,
    row: &'a SourceRow,
}

impl Line<'_> {
    fn cell(&self, field: Field) -> Option<&Cell> {
        let cell = self.row.cells.get(self.mapping.column(field)?)?;
        (*cell != Cell::Empty).then_some(cell)
    }

    fn text(&self, field: Field) -> String {
        let text = self.cell(field).map(Cell::text).unwrap_or_default();
        text.trim().to_owned()
    }

    fn need(&self, field: Field) -> Read<&Cell> {
        self.cell(field)
            .ok_or_else(|| format!("חסר ערך בשדה {}", field.label()))
    }

    fn invalid(&self, field: Field) -> String {
        format!("ערך לא תקין בשדה {}: {}", field.label(), self.text(field))
    }

    fn integer<T: TryFrom<i64>>(&self, field: Field) -> Read<Option<T>> {
        let Some(cell) = self.cell(field) else {
            return Ok(None);
        };
        cell.number()
            .filter(|n| n.fract() == 0.0 && (0.0..9e15).contains(n))
            .and_then(|n| T::try_from(n as i64).ok())
            .map(Some)
            .ok_or_else(|| self.invalid(field))
    }

    fn required_integer<T: TryFrom<i64>>(&self, field: Field) -> Read<T> {
        self.need(field)?;
        self.integer(field)?.ok_or_else(|| self.invalid(field))
    }

    /// Agorot. An empty cell is `None`.
    fn money(&self, field: Field) -> Read<Option<i64>> {
        match self.cell(field) {
            None => Ok(None),
            Some(cell) => cell.agorot().map(Some).ok_or_else(|| self.invalid(field)),
        }
    }

    fn date(&self, field: Field) -> Read<NaiveDate> {
        let cell = self.need(field)?;
        let chosen = self
            .mapping
            .column(field)
            .and_then(|column| self.mapping.date_orders.get(&column));
        let date = match (chosen, self.mapping.column(field)) {
            (Some(&order), _) => cell.date(Some(order)),
            (None, Some(column)) => self.sheet.date(self.at, column),
            (None, None) => None,
        };
        date.filter(|date| date.year() >= 1900)
            .ok_or_else(|| self.invalid(field))
    }

    /// The signed amount, positive on the entity's positive side, from one column or from the
    /// debit and credit pair.
    fn signed_amount(&self) -> Read<i64> {
        let amount = if self.mapping.signed() {
            self.money(Field::Amount)?.unwrap_or(0)
        } else {
            let debit = self.money(Field::Debit)?.unwrap_or(0);
            let credit = self.money(Field::Credit)?.unwrap_or(0);
            let net = debit.checked_sub(credit).ok_or("הסכום גדול מדי")?;
            match self.mapping.entity.positive_side() {
                Side::Debit => net,
                Side::Credit => -net,
            }
        };
        Ok(if self.mapping.reversed {
            -amount
        } else {
            amount
        })
    }

    fn side_of(&self, amount: i64) -> Side {
        let positive = self.mapping.entity.positive_side();
        match (amount >= 0, positive) {
            (true, side) => side,
            (false, Side::Debit) => Side::Credit,
            (false, Side::Credit) => Side::Debit,
        }
    }

    fn joined_name(&self) -> String {
        let name = format!("{} {}", self.text(Field::Name), self.text(Field::FirstName));
        name.trim().to_owned()
    }

    /// The source key of the customer of a row.
    fn customer_key(&self, code: Field) -> Read<String> {
        let code = self.text(code);
        let key = if code.is_empty() {
            normalize(&self.joined_name())
        } else {
            code
        };
        if key.is_empty() {
            return Err("חסר לקוח".to_owned());
        }
        Ok(key)
    }

    fn card(&self) -> Read<Customer> {
        let name = self.joined_name();
        if name.is_empty() {
            return Err(format!("חסר ערך בשדה {}", Field::Name.label()));
        }
        let kind = match self.text(Field::CardKind).as_str() {
            "" => CardKind::Customer,
            text => text.parse().map_err(|_| self.invalid(Field::CardKind))?,
        };
        let number = [Field::TaxId, Field::VatNumber]
            .into_iter()
            .map(|field| (field, self.text(field)))
            .find(|(_, text)| !text.is_empty() && text != "0");
        let tax_id = match number {
            None => None,
            Some((field, text)) => {
                // A spreadsheet drops the leading zeros of a number.
                let padded = format!("{text:0>8}");
                Some(TaxId::from_source(&padded).map_err(|_| self.invalid(field))?)
            }
        };
        let withholding = match self.text(Field::Withholding).as_str() {
            "" => WithholdingRate::default(),
            text => text.parse().map_err(|_| self.invalid(Field::Withholding))?,
        };
        let vat_dealer = match self.text(Field::VatDealer).as_str() {
            "" => None,
            "1" | "כן" | "yes" => Some(true),
            "0" | "לא" | "no" => Some(false),
            _ => return Err(self.invalid(Field::VatDealer)),
        };
        let phone = self.text(Field::Phone);
        let prefix = self.text(Field::PhonePrefix);
        Ok(Customer {
            name,
            kind,
            tax_id,
            address: self.text(Field::Address),
            city: self.text(Field::City),
            contact: self.text(Field::Contact),
            phone: match (prefix.is_empty(), phone.is_empty()) {
                (false, false) => format!("{prefix}-{phone}"),
                _ => phone,
            },
            email: self.text(Field::Email),
            payment_days: self.integer(Field::PaymentDays)?.unwrap_or(0),
            withholding,
            active: true,
            vat_dealer,
        })
    }

    fn payment(&self, amount: i64) -> Read<Payment> {
        let method = match self.text(Field::PaymentMethod).as_str() {
            "1" | "צק" | "צ'ק" | "שיק" | "cheque" => PaymentMethod::Cheque(Cheque {
                bank: self.required_integer(Field::Bank)?,
                branch: self.required_integer(Field::Branch)?,
                number: self.required_integer(Field::ChequeNumber)?,
                due: self.date(Field::DueDate)?,
            }),
            "2" | "מזומן" | "cash" => PaymentMethod::Cash,
            "העברה" | "העברה בנקאית" | "transfer" => PaymentMethod::BankTransfer,
            "אשראי" | "כרטיס אשראי" | "card" => PaymentMethod::CreditCard,
            _ => return Err(self.invalid(Field::PaymentMethod)),
        };
        Ok(Payment { method, amount })
    }
}

#[derive(Default)]
struct Builder {
    built: Built,
    /// Journal entries written one line per row, by date and reference.
    grouped: BTreeMap<(NaiveDate, String), JournalEntry>,
    /// Times each reference was used, which numbers its entries.
    numbers: BTreeMap<String, u32>,
    documents: BTreeMap<(&'static str, u32), ImportDocument>,
    /// Documents whose total a column recorded.
    totalled: BTreeSet<(&'static str, u32)>,
    receipts: BTreeMap<u32, ImportReceipt>,
    cards: BTreeSet<String>,
}

fn row<T>(key: impl Into<String>, value: T) -> Row<T> {
    Row {
        key: key.into(),
        value,
    }
}

fn section(entity: Entity) -> Section {
    match entity {
        Entity::Accounts => Section::Account,
        Entity::Cards => Section::Customer,
        Entity::Openings => Section::Opening,
        Entity::Journal => Section::Entry,
        Entity::Documents => Section::Document,
        Entity::Receipts => Section::Receipt,
        Entity::Items | Entity::StockCount => Section::Item,
        Entity::Bank => Section::BankAccount,
    }
}

impl Builder {
    fn number_of(&mut self, reference: &str) -> u32 {
        let number = self.numbers.entry(reference.to_owned()).or_default();
        *number += 1;
        *number
    }

    fn origin(&mut self, section: Section, key: &str, line: &Line<'_>) {
        let rows = self
            .built
            .origins
            .entry((section, key.to_owned()))
            .or_default();
        rows.push(line.row.number);
    }

    fn add(&mut self, line: &Line<'_>, options: &Options) -> Read<()> {
        match line.mapping.entity {
            Entity::Accounts => self.account(line),
            Entity::Cards => {
                let card = line.card()?;
                let key = line.customer_key(Field::Code)?;
                self.origin(Section::Customer, &key, line);
                self.built.batch.customers.push(row(key, card));
                Ok(())
            }
            Entity::Openings => self.opening(line, options),
            Entity::Journal => self.journal(line),
            Entity::Documents => match line.text(Field::RecordType).as_str() {
                "2" => self.receipt(line, Field::LineTotal),
                "" | "1" => self.document(line),
                _ => Err(line.invalid(Field::RecordType)),
            },
            Entity::Receipts => self.receipt(line, Field::Amount),
            Entity::Items => {
                let number = line.required_integer(Field::ItemNumber)?;
                let item = Item {
                    number,
                    name: line.text(Field::ItemName),
                    part_number: line.text(Field::PartNumber),
                    unit: line.text(Field::Unit),
                    cost: line.money(Field::Cost)?.unwrap_or(0),
                    price: line.money(Field::Price)?.unwrap_or(0),
                    vat_code: None,
                    group: None,
                    active: true,
                };
                self.origin(Section::Item, &number.to_string(), line);
                self.built.batch.items.push(row(number.to_string(), item));
                Ok(())
            }
            Entity::StockCount => Err("יתרות מלאי אינן נשמרות בספר".to_owned()),
            Entity::Bank => {
                let amount = line.signed_amount()?;
                if amount == 0 {
                    return Err("סכום בשורת דף בנק חייב להיות שונה מאפס".to_owned());
                }
                self.built.statement.push(StatementEntry {
                    value_date: line.date(Field::Date)?,
                    amount,
                    reference: line.text(Field::Reference),
                    description: line.text(Field::Description),
                });
                Ok(())
            }
        }
    }

    fn account(&mut self, line: &Line<'_>) -> Read<()> {
        let code = line.required_integer(Field::AccountCode)?;
        let kind = match line.text(Field::AccountKind).as_str() {
            "נכס" | "asset" => AccountType::Asset,
            "התחייבות" | "liability" => AccountType::Liability,
            "הון" | "equity" => AccountType::Equity,
            "הכנסה" | "income" => AccountType::Income,
            "הוצאה" | "expense" => AccountType::Expense,
            _ => return Err(line.invalid(Field::AccountKind)),
        };
        let account = Account {
            code,
            name: line.text(Field::AccountName),
            side: kind.normal_side(),
            kind,
            sort_code: line.integer(Field::SortCode)?,
            vat_code: None,
            report_section: String::new(),
        };
        self.origin(Section::Account, &code.to_string(), line);
        self.built
            .batch
            .accounts
            .push(row(code.to_string(), account));
        Ok(())
    }

    fn opening(&mut self, line: &Line<'_>, options: &Options) -> Read<()> {
        let account = line.required_integer(Field::Account)?;
        let year = line
            .integer(Field::Year)?
            .or(options.year)
            .ok_or("לא צוינה שנת יתרות הפתיחה")?;
        let amount = line.signed_amount()?;
        if amount != 0 {
            let opening = ImportOpening {
                year,
                account,
                side: line.side_of(amount),
                amount: amount.abs(),
            };
            let key = format!("{year}:{account}");
            self.origin(Section::Opening, &key, line);
            self.built.batch.openings.push(row(key, opening));
        }
        Ok(())
    }

    fn journal(&mut self, line: &Line<'_>) -> Read<()> {
        let date = line.date(Field::Date)?;
        let amount = line.signed_amount()?;
        if amount == 0 {
            return Err("סכום התנועה הוא אפס".to_owned());
        }
        let project = line.integer(Field::Project)?.filter(|&code| code > 0);
        let posting = |account, side| JournalLine {
            account,
            side,
            amount: amount.abs(),
            project,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        let mut reference = line.text(Field::Reference);
        let entry = |reference: String, number, lines| JournalEntry {
            date,
            reference,
            number,
            description: line.text(Field::Description),
            status: EntryStatus::Open,
            lines,
        };
        if line.mapping.column(Field::DebitAccount).is_some() {
            let debit = line.required_integer(Field::DebitAccount)?;
            let credit = line.required_integer(Field::CreditAccount)?;
            if reference.is_empty() {
                reference = format!("שורה {}", line.row.number);
            }
            // A negative amount reverses the movement between the two accounts.
            let lines = vec![
                posting(debit, line.side_of(amount)),
                posting(credit, line.side_of(-amount)),
            ];
            let number = self.number_of(&reference);
            let key = format!("{date}:{reference}:{number}");
            let value = entry(reference, number, lines);
            self.origin(Section::Entry, &key, line);
            self.built.batch.entries.push(row(key, value));
        } else {
            let account = line.required_integer(Field::Account)?;
            if reference.is_empty() {
                return Err(format!("חסר ערך בשדה {}", Field::Reference.label()));
            }
            let key = (date, reference.clone());
            if !self.grouped.contains_key(&key) {
                let number = self.number_of(&reference);
                let value = entry(reference, number, Vec::new());
                self.grouped.insert(key.clone(), value);
            }
            let mut source = String::new();
            if let Some(entry) = self.grouped.get_mut(&key) {
                entry.lines.push(posting(account, line.side_of(amount)));
                source = format!("{date}:{}:{}", key.1, entry.number);
            }
            self.origin(Section::Entry, &source, line);
        }
        Ok(())
    }

    /// Adds the card a document or receipt row describes, once per customer.
    fn source_card(&mut self, line: &Line<'_>) -> Read<String> {
        let key = line.customer_key(Field::Customer)?;
        self.origin(Section::Customer, &key, line);
        if !line.joined_name().is_empty() && !self.cards.contains(&key) {
            let card = line.card()?;
            self.cards.insert(key.clone());
            self.built.batch.customers.push(row(key.clone(), card));
        }
        Ok(key)
    }

    fn document(&mut self, line: &Line<'_>) -> Read<()> {
        let kind = match line.text(Field::DocType).as_str() {
            "" | "1" => DocumentKind::TaxInvoice,
            "3" => return Err("חשבונית זיכוי אינה מיובאת מטבלה".to_owned()),
            text => text.parse().map_err(|_| line.invalid(Field::DocType))?,
        };
        let number = line.required_integer(Field::Number)?;
        let date = line.date(Field::Date)?;
        let customer = self.source_card(line)?;
        let quantity = match line.cell(Field::Quantity) {
            None => 1000,
            Some(cell) => cell
                .number()
                .map(|q| q * 1000.0)
                .filter(|q| (q - q.round()).abs() < 1e-6 && q.abs() < 9e15)
                .map(|q| q.round() as i64)
                .ok_or_else(|| line.invalid(Field::Quantity))?,
        };
        let unit_price = match line.money(Field::UnitPrice)? {
            Some(price) => price,
            None => {
                let whole = match line.money(Field::LineTotal)? {
                    Some(total) => total,
                    None => line.money(Field::Total)?.ok_or("חסר מחיר או סכום שורה")?,
                };
                let each = i128::from(whole) * 1000;
                let quantity = i128::from(quantity);
                if quantity == 0 || each % quantity != 0 {
                    return Err("הסכום אינו מתחלק בכמות".to_owned());
                }
                i64::try_from(each / quantity).map_err(|_| "הסכום גדול מדי")?
            }
        };
        let due = match line.cell(Field::DueDate) {
            Some(_) => Some(line.date(Field::DueDate)?),
            None => None,
        };
        let total = line.money(Field::Total)?;
        let key = (kind.code(), number);
        self.origin(Section::Document, &format!("{}:{number}", key.0), line);
        let document = self.documents.entry(key).or_insert_with(|| ImportDocument {
            kind,
            number,
            date,
            due,
            customer: customer.clone(),
            notes: String::new(),
            lines: Vec::new(),
            total: 0,
            history: None,
        });
        if document.date != date || document.customer != customer {
            return Err(format!("לשורות של מסמך {number} תאריך או לקוח שונים"));
        }
        if let Some(total) = total {
            document.total = total;
            self.totalled.insert(key);
        }
        document.lines.push(DocumentLine {
            item: None,
            description: line.text(Field::ItemName),
            quantity,
            unit_price,
            sort_code: line.integer(Field::SortCode)?.filter(|&code| code > 0),
            project: line.integer(Field::Project)?.filter(|&code| code > 0),
        });
        Ok(())
    }

    fn receipt(&mut self, line: &Line<'_>, amount: Field) -> Read<()> {
        let number: u32 = line.required_integer(Field::Number)?;
        let date = line.date(Field::Date)?;
        let amount = line.money(amount)?.ok_or("חסר סכום")?;
        let payment = line.payment(amount)?;
        let customer = self.source_card(line)?;
        self.origin(Section::Receipt, &number.to_string(), line);
        let receipt = self
            .receipts
            .entry(number)
            .or_insert_with(|| ImportReceipt {
                number,
                date,
                customer: customer.clone(),
                notes: line.text(Field::Description),
                payments: Vec::new(),
            });
        if receipt.date != date || receipt.customer != customer {
            return Err(format!("לשורות של קבלה {number} תאריך או לקוח שונים"));
        }
        receipt.payments.push(payment);
        Ok(())
    }

    fn finish(mut self, options: &Options) -> Built {
        for ((date, reference), entry) in self.grouped {
            let key = format!("{date}:{reference}:{}", entry.number);
            self.built.batch.entries.push(row(key, entry));
        }
        for (key, mut document) in self.documents {
            let name = format!("{}:{}", key.0, key.1);
            if !self.totalled.contains(&key) {
                let content = document.to_content(0);
                match content.totals(options.vat_rate) {
                    Ok(totals) => document.total = totals.total,
                    Err(error) => self.built.issues.push(Issue {
                        section: Section::Document,
                        key: name.clone(),
                        severity: Severity::Blocking,
                        message: error.to_string(),
                    }),
                }
            }
            self.built.batch.documents.push(row(name, document));
        }
        for (number, receipt) in self.receipts {
            self.built
                .batch
                .receipts
                .push(row(number.to_string(), receipt));
        }
        self.built
    }
}

impl ColumnMapping {
    /// Reads every row. Refused while a required field has no column.
    pub fn build(&self, sheet: &Sheet, options: &Options) -> Result<Built, MappingError> {
        let mut missing = self.missing();
        if self.entity == Entity::Openings
            && options.year.is_none()
            && self.column(Field::Year).is_none()
        {
            missing.push(Field::Year.label().to_owned());
        }
        if !missing.is_empty() {
            return Err(MappingError::Missing(missing));
        }
        let mut builder = Builder::default();
        builder.built.batch.source = Source {
            system: "table".to_owned(),
            fingerprint: options.fingerprint.clone(),
        };
        for (at, source) in sheet.rows.iter().enumerate() {
            let line = Line {
                sheet,
                mapping: self,
                at,
                row: source,
            };
            let blank = self
                .columns
                .iter()
                .enumerate()
                .filter(|(_, column)| column.field.is_some())
                .all(|(column, _)| matches!(source.cells.get(column), None | Some(Cell::Empty)));
            if blank {
                continue;
            }
            if let Err(message) = builder.add(&line, options) {
                builder.built.issues.push(Issue {
                    section: section(self.entity),
                    key: format!("row {}", source.number),
                    severity: Severity::Blocking,
                    message,
                });
            }
        }
        Ok(builder.finish(options))
    }
}
