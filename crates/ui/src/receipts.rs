//! Receipts (קבלות): the list with what is still open for payment, a new receipt with its payment
//! lines, and closing a receipt against the customer's open documents.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use auden_core::aging::OpenEntry;
use auden_core::customer::{CardKind, WithholdingRate};
use auden_core::document::DocumentError;
use auden_core::money::parse_agorot;
use auden_core::print::Mark;
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent, ReceiptError};
use auden_store::{
    Allocation, BookDb, BusinessDb, CodeList, DonationContent, DonorIdentity, Institution,
    InstitutionKind, OpenDocument, PrintSource, Receipt, RegisterCode, StoreError,
};
use chrono::NaiveDate;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Stateful, Window,
    div, prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::Field;
use crate::kit::{self, Icon, MenuItem, Tone, Variant, ltr, t};
use crate::print_action;
use crate::theme as th;

const METHODS: [&str; 4] = ["מזומן", "צ'ק", "העברה בנקאית", "כרטיס אשראי"];
const CHEQUE: usize = 1;
/// How many customers are offered under the search box.
const OFFERED: usize = 5;
const KEYS: &str = "Enter לשדה הבא, חץ למטה להצעות, Ctrl+Enter שמירה, Esc ביטול";
/// How a donor may be identified; the first leaves it to the customer's card.
const IDENTITIES: [(&str, Option<DonorIdentity>); 6] = [
    ("לפי כרטיס הלקוח", None),
    ("יחיד", Some(DonorIdentity::Person)),
    ("תאגיד", Some(DonorIdentity::Company)),
    ("תושב חוץ", Some(DonorIdentity::Foreign)),
    ("ללא מספר מזהה", Some(DonorIdentity::NoId)),
    ("עילום שם", Some(DonorIdentity::Anonymous)),
];

/// One payment line as typed.
#[derive(Clone, Default)]
struct PayText {
    /// An index into `METHODS`.
    method: usize,
    amount: String,
    bank: String,
    branch: String,
    number: String,
    due: String,
}

impl PayText {
    fn parse(&self) -> Result<Payment, String> {
        let amount = parse_agorot(&self.amount).map_err(|e| e.to_string())?;
        if amount <= 0 {
            return Err(ReceiptError::NotPositive.to_string());
        }
        let method = match self.method {
            CHEQUE => {
                let cheque = || ReceiptError::ChequeDetails.to_string();
                let bank = self.bank.trim().parse().map_err(|_| cheque())?;
                let branch = self.branch.trim().parse().map_err(|_| cheque())?;
                let number = self.number.trim().parse().map_err(|_| cheque())?;
                if bank == 0 || branch == 0 || number == 0 {
                    return Err(cheque());
                }
                let due = parse_day(&self.due)?.ok_or("תאריך הפירעון הוא שדה חובה")?;
                PaymentMethod::Cheque(Cheque {
                    bank,
                    branch,
                    number,
                    due,
                })
            }
            2 => PaymentMethod::BankTransfer,
            3 => PaymentMethod::CreditCard,
            _ => PaymentMethod::Cash,
        };
        Ok(Payment { method, amount })
    }
}

/// What the typed closing amounts add up to, checked against the documents and the money.
struct Closing {
    allocations: Vec<Allocation>,
    /// One entry for every open document.
    errors: Vec<Option<String>>,
    sum: i64,
    /// The receipt asks to close more than it holds.
    over: Option<String>,
}

impl Closing {
    /// `typed` holds the text of every document's amount; empty leaves it as it is.
    fn check(open: &[OpenDocument], typed: &[String], available: i64) -> Self {
        let mut closing = Closing {
            allocations: Vec::new(),
            errors: Vec::new(),
            sum: 0,
            over: None,
        };
        for (document, text) in open.iter().zip(typed) {
            let amount =
                match text.trim() {
                    "" => Ok(None),
                    text => parse_agorot(text)
                        .map_err(|e| e.to_string())
                        .and_then(|amount| match amount {
                            a if a <= 0 => Err(ReceiptError::NotPositive.to_string()),
                            a if a > document.balance => Err(ReceiptError::ExceedsBalance {
                                amount: ils(a),
                                balance: ils(document.balance),
                            }
                            .to_string()),
                            a => Ok(Some(a)),
                        }),
                };
            match amount {
                Ok(Some(amount)) => {
                    closing.sum = closing.sum.saturating_add(amount);
                    closing.allocations.push(Allocation {
                        kind: document.kind,
                        number: document.number,
                        amount,
                    });
                    closing.errors.push(None);
                }
                Ok(None) => closing.errors.push(None),
                Err(e) => closing.errors.push(Some(e)),
            }
        }
        if closing.sum > available {
            closing.over = Some(
                ReceiptError::ExceedsReceipt {
                    amount: ils(closing.sum),
                    available: ils(available),
                }
                .to_string(),
            );
        }
        closing
    }

    fn is_valid(&self) -> bool {
        self.over.is_none() && self.errors.iter().all(Option::is_none)
    }
}

/// The receipts, the open documents and the customers' names, as read from the book.
#[derive(Default)]
struct Loaded {
    /// Newest first.
    receipts: Vec<Receipt>,
    open: Vec<OpenEntry>,
    /// Cards a receipt may be written for, ordered by name.
    customers: Vec<(i64, String)>,
    names: HashMap<i64, String>,
    /// Withholding rate of every card.
    rates: HashMap<i64, WithholdingRate>,
    /// Receipt types a donation can be issued with.
    donation_types: Vec<RegisterCode>,
    institution: Institution,
    /// Numbers of the receipts that are donations.
    donations: HashSet<u32>,
    /// Numbers of the donation receipts that have no report number yet.
    waiting: HashSet<u32>,
}

impl Loaded {
    fn name(&self, id: i64) -> &str {
        self.names.get(&id).map_or("", String::as_str)
    }
}

fn open_book(db: &PathBuf, book: &str) -> Result<BookDb, StoreError> {
    BusinessDb::open(db)?.open_book(&book.parse()?)
}

fn read(book: &BookDb) -> Result<Loaded, StoreError> {
    // The store compares ISO text, so the ends stay within four digit years.
    let from = NaiveDate::from_ymd_opt(0, 1, 1).unwrap_or_default();
    let to = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default();
    let mut receipts = book.list_receipts(from, to)?;
    receipts.sort_by_key(|r| std::cmp::Reverse((r.content.date, r.number)));
    let cards = book.list_customers()?;
    let mut donations = HashSet::new();
    for receipt in &receipts {
        if book.donation_record(receipt.number)?.is_some() {
            donations.insert(receipt.number);
        }
    }
    Ok(Loaded {
        donation_types: book
            .register_codes(CodeList::ReceiptType)?
            .into_iter()
            .filter(|c| c.section46 || c.donation)
            .collect(),
        institution: book.institution()?,
        donations,
        waiting: book
            .awaiting_report()?
            .iter()
            .map(|p| p.receipt_number)
            .collect(),
        receipts,
        open: book.open_entries(None, None)?,
        names: cards
            .iter()
            .map(|c| (c.id, c.customer.name.clone()))
            .collect(),
        rates: cards
            .iter()
            .map(|c| (c.id, c.customer.withholding))
            .collect(),
        customers: cards
            .into_iter()
            .filter(|c| c.customer.active && c.customer.kind != CardKind::Supplier)
            .map(|c| (c.id, c.customer.name))
            .collect(),
    })
}

struct PayFields {
    /// Keeps element ids stable when a line above is removed.
    id: u64,
    method: usize,
    amount: Entity<Field>,
    bank: Entity<Field>,
    branch: Entity<Field>,
    number: Entity<Field>,
    due: Entity<Field>,
}

impl PayFields {
    fn text(&self, cx: &gpui::App) -> PayText {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        PayText {
            method: self.method,
            amount: text(&self.amount),
            bank: text(&self.bank),
            branch: text(&self.branch),
            number: text(&self.number),
            due: text(&self.due),
        }
    }
}

/// What a donation receipt asks for on top of the money.
struct DonationForm {
    /// The code of the receipt type.
    kind: u32,
    /// An index into `IDENTITIES`.
    identity: usize,
    purpose: Entity<Field>,
}

/// A receipt being written, or a stored one that still has money to close documents with.
struct Form {
    existing: Option<Receipt>,
    donation: Option<DonationForm>,
    date: Entity<Field>,
    search: Entity<Field>,
    customer: Option<i64>,
    /// Withholding rate of the chosen customer's card.
    rate: WithholdingRate,
    payments: Vec<PayFields>,
    next_line: u64,
    /// The customer's open documents, each with the amount to close.
    open: Vec<(OpenDocument, Entity<Field>)>,
    /// A save was attempted, so every error is shown.
    tried: bool,
    failed: Option<String>,
    /// The customers offered under the search box.
    offers: Vec<FocusHandle>,
    /// Cancel was pressed once on a form with something in it.
    leaving: bool,
    /// The box to focus when the form is next drawn.
    land: Option<FocusHandle>,
}

impl Form {
    /// The money the receipt can close documents with, from the payment lines that can be read.
    fn available(&self, cx: &gpui::App) -> i64 {
        match &self.existing {
            Some(receipt) => receipt.unallocated,
            // No withholding and no documents to close.
            None if self.donation.is_some() => self
                .payments
                .iter()
                .filter_map(|p| p.text(cx).parse().ok())
                .fold(0_i64, |sum, p| sum.saturating_add(p.amount)),
            None => {
                let net = self
                    .payments
                    .iter()
                    .filter_map(|p| p.text(cx).parse().ok())
                    .fold(0_i64, |sum, p| sum.saturating_add(p.amount));
                let typed = self
                    .open
                    .iter()
                    .filter_map(|(_, field)| parse_agorot(field.read(cx).text()).ok())
                    .fold(0_i64, i64::saturating_add);
                self.rate.gross_of(net, typed).unwrap_or(net)
            }
        }
    }

    /// The boxes of the form in the order Enter walks them.
    fn boxes(&self, cx: &App) -> Vec<FocusHandle> {
        let mut fields: Vec<&Entity<Field>> = Vec::new();
        if self.existing.is_none() {
            fields.push(&self.date);
            if self.customer.is_none() {
                fields.push(&self.search);
            }
            fields.extend(self.donation.as_ref().map(|d| &d.purpose));
            for line in &self.payments {
                fields.push(&line.amount);
                if line.method == CHEQUE {
                    fields.extend([&line.bank, &line.branch, &line.number, &line.due]);
                }
            }
        }
        if self.donation.is_none() {
            fields.extend(self.open.iter().map(|(_, field)| field));
        }
        fields.into_iter().map(|f| f.focus_handle(cx)).collect()
    }

    /// Something was typed that leaving would lose.
    fn dirty(&self, cx: &App) -> bool {
        let typed = |field: &Entity<Field>| !field.read(cx).text().is_empty();
        let picked = self.existing.is_none() && self.customer.is_some();
        picked
            || typed(&self.search)
            || self.donation.as_ref().is_some_and(|d| typed(&d.purpose))
            || self.open.iter().any(|(_, field)| typed(field))
            || self.payments.iter().any(|p| {
                let fields = [&p.amount, &p.bank, &p.branch, &p.number, &p.due];
                fields.into_iter().any(typed)
            })
    }

    fn closing(&self, cx: &gpui::App) -> Closing {
        let (documents, typed): (Vec<_>, Vec<_>) = self
            .open
            .iter()
            .filter(|_| self.donation.is_none())
            .map(|(d, field)| (d.clone(), field.read(cx).text().to_owned()))
            .unzip();
        Closing::check(&documents, &typed, self.available(cx))
    }

    fn content(&self, cx: &gpui::App) -> Option<ReceiptContent> {
        let payments = self
            .payments
            .iter()
            .map(|p| p.text(cx).parse().ok())
            .collect::<Option<Vec<_>>>()?;
        let content = ReceiptContent {
            date: parse_day(self.date.read(cx).text()).ok()??,
            customer: self.customer?,
            notes: String::new(),
            payments,
        };
        content.total().ok()?;
        Some(content)
    }
}

pub struct Receipts {
    db: PathBuf,
    book: Option<String>,
    loaded: Result<Loaded, String>,
    form: Option<Form>,
    /// What the last save did, shown above the list.
    saved: Option<String>,
    /// The outcome of saving a receipt for printing.
    printed: Option<print_action::Outcome>,
}

fn new_field(latin: bool, cx: &mut Context<Receipts>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    // Typing changes the totals and what is left to close.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Receipts {
    pub fn new(db: PathBuf, book: Option<String>) -> Self {
        let mut this = Receipts {
            db,
            book,
            loaded: Ok(Loaded::default()),
            form: None,
            saved: None,
            printed: None,
        };
        this.reload();
        this
    }

    fn reload(&mut self) {
        self.loaded = match &self.book {
            Some(book) => open_book(&self.db, book)
                .and_then(|book| read(&book))
                .map_err(|e| e.to_string()),
            None => Ok(Loaded::default()),
        };
    }

    /// Back to the list, read again.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.saved = None;
        self.printed = None;
        self.reload();
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.visit(cx);
    }

    /// An empty form, or with `existing` the closing of a stored receipt.
    fn start(&mut self, existing: Option<Receipt>, cx: &mut Context<Self>) {
        if self.book.is_none() {
            return;
        }
        kit::close_menu();
        self.saved = None;
        let date = new_field(true, cx);
        let today = day(chrono::Local::now().date_naive());
        date.update(cx, |f, cx| f.set(&today, cx));
        let customer = existing.as_ref().map(|r| r.content.customer);
        let new = existing.is_none();
        self.form = Some(Form {
            existing,
            donation: None,
            date,
            search: new_field(false, cx),
            customer: None,
            rate: WithholdingRate::default(),
            payments: Vec::new(),
            next_line: 0,
            open: Vec::new(),
            tried: false,
            failed: None,
            offers: doc_new::offer_handles(cx),
            leaving: false,
            land: None,
        });
        if new {
            self.add_payment(cx);
        }
        self.choose(customer, cx);
        if let Some(form) = &mut self.form {
            form.land = match new {
                true => Some(form.search.focus_handle(cx)),
                false => form.boxes(cx).into_iter().next(),
            };
        }
    }

    pub fn take_land(&mut self) -> Option<FocusHandle> {
        self.form.as_mut()?.land.take()
    }

    /// The customers the search box offers.
    fn found_customers(&self, cx: &App) -> Vec<(i64, String)> {
        let (Some(form), Ok(loaded)) = (&self.form, &self.loaded) else {
            return Vec::new();
        };
        if form.existing.is_some() || form.customer.is_some() {
            return Vec::new();
        }
        let search = form.search.read(cx).text().trim().to_lowercase();
        loaded
            .customers
            .iter()
            .filter(|c| c.1.to_lowercase().contains(&search))
            .take(OFFERED)
            .cloned()
            .collect()
    }

    /// Picks the customer from the search and moves on to the money.
    fn take_customer(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(Some(id), cx);
        let first = self.form.as_ref().and_then(|f| f.payments.first());
        if let Some(line) = first {
            doc_new::focus_on(&line.amount.focus_handle(cx), window, cx);
        }
    }

    /// Enter in a box goes to the next one. On the customer search it picks the first name.
    fn next_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = &self.form else {
            return false;
        };
        if form.customer.is_none() && form.search.focus_handle(cx).is_focused(window) {
            if let Some(&(id, _)) = self.found_customers(cx).first() {
                self.take_customer(id, window, cx);
            }
            return true;
        }
        let boxes = form.boxes(cx);
        let Some(at) = boxes.iter().position(|f| f.is_focused(window)) else {
            return false;
        };
        if let Some(next) = boxes.get(at + 1) {
            doc_new::focus_on(next, window, cx);
        }
        true
    }

    fn arrow(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let found = self.found_customers(cx).len();
        let Some(form) = &self.form else {
            return false;
        };
        let search = form.search.focus_handle(cx);
        doc_new::walk_offers(&search, &form.offers[..found], down, window, cx)
    }

    /// The keys of the form that act before the focused control sees them.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_none() {
            return;
        }
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                self.save(cx);
                true
            }
            Some(FormKey::Next) => self.next_box(window, cx),
            Some(FormKey::Up) => self.arrow(false, window, cx),
            Some(FormKey::Down) => self.arrow(true, window, cx),
            None => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.form.is_some() && doc_new::is_escape(event) {
            self.cancel(cx);
            cx.stop_propagation();
        }
    }

    /// Back to the list. A form with something in it asks for a second press.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        match &mut self.form {
            Some(form) if !form.leaving && form.dirty(cx) => {
                form.leaving = true;
                cx.notify();
            }
            _ => self.visit(cx),
        }
    }

    /// The customer and the total of the listed receipt for this customer's money.
    #[cfg(test)]
    pub fn listed(&self, total: i64) -> Option<String> {
        let loaded = self.loaded.as_ref().ok()?;
        let found = loaded.receipts.iter().find(|r| r.total == total)?;
        Some(loaded.name(found.content.customer).to_owned())
    }

    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.start(None, cx);
    }

    fn add_payment(&mut self, cx: &mut Context<Self>) {
        let line = PayFields {
            id: self.form.as_ref().map_or(0, |f| f.next_line),
            method: 0,
            amount: new_field(true, cx),
            bank: new_field(true, cx),
            branch: new_field(true, cx),
            number: new_field(true, cx),
            due: new_field(true, cx),
        };
        if let Some(form) = &mut self.form {
            form.next_line += 1;
            form.payments.push(line);
        }
        cx.notify();
    }

    /// Picks the customer and lists what they still owe.
    fn choose(&mut self, customer: Option<i64>, cx: &mut Context<Self>) {
        let found = match (&self.book, customer) {
            (Some(book), Some(id)) => {
                open_book(&self.db, book).and_then(|book| book.open_documents(id))
            }
            _ => Ok(Vec::new()),
        };
        let (documents, failed) = match found {
            Ok(documents) => (documents, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let open = documents
            .into_iter()
            .map(|d| (d, new_field(true, cx)))
            .collect();
        if let Some(form) = &mut self.form {
            form.customer = customer;
            form.rate = customer
                .and_then(|id| self.loaded.as_ref().ok()?.rates.get(&id).copied())
                .unwrap_or_default();
            form.open = open;
            form.failed = failed;
        }
        cx.notify();
    }

    /// Turns the new receipt into a donation receipt, or back.
    fn set_donation(&mut self, on: bool, cx: &mut Context<Self>) {
        let types = self.loaded.as_ref().map(|l| &l.donation_types[..]);
        let first = types.ok().and_then(|types| {
            let approved = types.iter().find(|c| c.section46);
            approved.or(types.first()).map(|c| c.code)
        });
        let donation = first.filter(|_| on).map(|kind| DonationForm {
            kind,
            identity: 0,
            purpose: new_field(false, cx),
        });
        if let Some(form) = &mut self.form {
            form.donation = donation;
            form.failed = None;
        }
        cx.notify();
    }

    /// Types into a document's amount all of it that the receipt still covers.
    fn fill_balance(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let Some((document, field)) = form.open.get(index) else {
            return;
        };
        let others: i64 = {
            let closing = form.closing(cx);
            let typed = parse_agorot(field.read(cx).text()).unwrap_or(0);
            let counted = closing
                .allocations
                .iter()
                .any(|a| a.kind == document.kind && a.number == document.number);
            closing.sum - if counted { typed } else { 0 }
        };
        let amount = document.balance.min(form.available(cx) - others);
        if amount > 0 {
            let text = auden_core::money::format_agorot(amount);
            field.clone().update(cx, |f, cx| f.set(&text, cx));
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(form), Some(book)) = (&mut self.form, &self.book) else {
            return;
        };
        form.tried = true;
        form.failed = None;
        let closing = form.closing(cx);
        cx.notify();
        if !closing.is_valid() {
            return;
        }
        if let Some(donation) = &form.donation {
            let Some(receipt) = form.content(cx) else {
                return;
            };
            let content = DonationContent {
                receipt,
                receipt_type: donation.kind,
                identity: IDENTITIES[donation.identity].1,
                purpose: donation.purpose.read(cx).text().to_owned(),
            };
            match open_book(&self.db, book).and_then(|b| b.add_donation(&content)) {
                Ok(receipts) => {
                    let numbers: Vec<String> =
                        receipts.iter().map(|r| ltr(r.number.to_string())).collect();
                    self.visit(cx);
                    self.saved = Some(match &numbers[..] {
                        [number] => format!("קבלה {number} נשמרה"),
                        _ => format!("נשמרו קבלות {}", numbers.join(", ")),
                    });
                }
                Err(e) => form.failed = Some(e.to_string()),
            }
            return;
        }
        let stored = match &form.existing {
            Some(receipt) => {
                if closing.allocations.is_empty() {
                    form.failed = Some("יש להקליד סכום לסגירה לפחות במסמך אחד".to_owned());
                    return;
                }
                open_book(&self.db, book)
                    .and_then(|b| b.close_documents(receipt.number, &closing.allocations))
            }
            None => {
                let Some(content) = form.content(cx) else {
                    return;
                };
                open_book(&self.db, book)
                    .and_then(|b| b.add_receipt(&content, &closing.allocations))
            }
        };
        match stored {
            Ok(receipt) => {
                self.visit(cx);
                self.saved = Some(format!("קבלה {} נשמרה", ltr(receipt.number.to_string())));
            }
            Err(e) => form.failed = Some(e.to_string()),
        }
    }

    /// `AUDEN_DIALOG=new-filled|new-saved`: cash and a cheque, partly closing the tax invoice.
    pub fn fill_sample(&mut self, cx: &mut Context<Self>) {
        let customer = self.loaded.as_ref().ok().and_then(|loaded| {
            let mut open = loaded.open.iter();
            open.find(|e| e.kind == auden_core::document::DocumentKind::TaxInvoice)
                .map(|e| e.item.customer)
        });
        self.start_new(cx);
        self.choose(customer, cx);
        self.add_payment(cx);
        let due = day(chrono::Local::now().date_naive() + chrono::Days::new(30));
        let Some(form) = &mut self.form else { return };
        let [cash, cheque] = &mut form.payments[..] else {
            return;
        };
        cash.amount.update(cx, |f, cx| f.set("2000", cx));
        cheque.method = CHEQUE;
        for (field, text) in [
            (&cheque.amount, "5000"),
            (&cheque.bank, "12"),
            (&cheque.branch, "640"),
            (&cheque.number, "100482"),
            (&cheque.due, due.as_str()),
        ] {
            field.update(cx, |f, cx| f.set(text, cx));
        }
        let invoice = form
            .open
            .iter()
            .find(|(d, _)| d.kind == auden_core::document::DocumentKind::TaxInvoice);
        if let Some((_, field)) = invoice {
            field.update(cx, |f, cx| f.set("6000", cx));
        }
    }

    /// `AUDEN_DIALOG=donation|donation-saved|donation-expired`, on the demo book only: a public
    /// institution and a donation from the card that has an ID number.
    pub fn fill_donation_sample(&mut self, step: &str, cx: &mut Context<Self>) {
        let today = chrono::Local::now().date_naive();
        let until = match step {
            "donation-expired" => today - chrono::Days::new(10),
            _ => today + chrono::Days::new(200),
        };
        let Some(book) = &self.book else { return };
        let prepared = open_book(&self.db, book).and_then(|book| {
            let income = book
                .list_accounts()?
                .into_iter()
                .find(|a| a.kind == auden_core::account::AccountType::Income);
            book.save_institution(&Institution {
                kind: Some(InstitutionKind::Association),
                tax_file: "935000017".to_owned(),
                section46_from: None,
                section46_until: Some(until),
                donation_income_account: income.map(|a| a.code),
            })?;
            crate::donation_settings::ensure_receipt_types(&book)?;
            let donor = book
                .list_customers()?
                .into_iter()
                .find(|c| c.customer.tax_id.is_some() && c.customer.kind != CardKind::Supplier);
            Ok(donor.map(|c| c.id))
        });
        let Ok(donor) = prepared else { return };
        self.reload();
        self.start_new(cx);
        self.choose(donor, cx);
        self.set_donation(true, cx);
        let Some(form) = &mut self.form else { return };
        if let Some(line) = form.payments.first() {
            line.amount.update(cx, |f, cx| f.set("360", cx));
        }
        if let Some(donation) = &form.donation {
            donation.purpose.update(cx, |f, cx| f.set("קרן המלגות", cx));
        }
        if step != "donation" {
            self.save(cx);
        }
    }

    pub fn scroll_id(&self) -> &'static str {
        match self.form {
            Some(_) => "receipt-form",
            None => "receipts",
        }
    }

    /// The buttons beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.book.as_ref()?;
        if self.form.is_none() {
            // With no receipt yet the empty state holds the screen's one action.
            if self.loaded.as_ref().is_ok_and(|l| l.receipts.is_empty()) {
                return None;
            }
            let new = kit::button("receipts-new", t("קבלה חדשה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
            return Some(new.into_any_element());
        }
        let leaving = self.form.as_ref().is_some_and(|f| f.leaving);
        let (label, variant) = if leaving {
            ("יציאה בלי שמירה", Variant::DangerQuiet)
        } else {
            ("ביטול", Variant::Standard)
        };
        let cancel = kit::button("receipt-cancel", t(label), variant)
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)));
        let save = kit::button("receipt-save", t("שמירה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let row = kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(cancel)
            .child(save);
        Some(row.into_any_element())
    }

    /// The page body.
    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return kit::no_business(Icon::Page, "הקבלות יופיעו אחרי בחירת עסק");
        }
        let loaded = match &self.loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                return kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את הקבלות"), Some(t(error)));
            }
        };
        match &self.form {
            Some(form) => self.form_body(form, loaded, cx),
            None => self.lists(loaded, cx),
        }
    }

    fn lists(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let saved = self
            .saved
            .as_ref()
            .map(|text| kit::banner(Tone::Ok, t(text), None));
        let rows: Vec<Vec<AnyElement>> = loaded
            .receipts
            .iter()
            .map(|r| self.row(r, loaded.name(r.content.customer), cx))
            .collect();
        let receipts = if rows.is_empty() {
            let first = kit::button("receipts-first", t("רישום קבלה ראשונה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
            kit::empty_state(Icon::Wallet, t("עדיין לא נרשמו קבלות"), Some(first))
        } else {
            let headers = ["מספר", "תאריך", "לקוח", "סכום", "הוקצה", "לא הוקצה"].map(t);
            let mut headers = headers.to_vec();
            headers.push("".into());
            kit::table(
                headers,
                &[1.4, 1.1, 1.5, 1., 1., 1., 1.6],
                &[1, 3, 4, 5],
                rows,
            )
        };
        let open: Vec<Vec<AnyElement>> = loaded
            .open
            .iter()
            .map(|e| {
                let number = e.number.to_string();
                vec![
                    cell(t(e.kind.label())),
                    cell(ltr(number)),
                    cell(t(loaded.name(e.item.customer))),
                    kit::money(e.total).into_any_element(),
                    kit::money(e.item.balance).into_any_element(),
                ]
            })
            .collect();
        let open = (!open.is_empty()).then(|| {
            kit::group(t("מסמכים פתוחים")).child(kit::table(
                ["סוג", "מספר", "לקוח", "סה\"כ", "יתרה לתשלום"]
                    .map(t)
                    .to_vec(),
                &[1.3, 0.6, 2., 1.2, 1.2],
                &[3, 4],
                open,
            ))
        });
        let printed = self.printed.as_ref().map(print_action::banner);
        kit::groups()
            .children(saved)
            .children(printed)
            .child(receipts)
            .children(open)
    }

    fn row(&self, receipt: &Receipt, customer: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let number = receipt.number;
        let cancelled = receipt.cancelled_on.is_some();
        let loaded = self.loaded.as_ref().ok();
        let donation = loaded.is_some_and(|l| l.donations.contains(&number));
        let waiting = loaded.is_some_and(|l| l.waiting.contains(&number));
        let allocated = if cancelled || donation {
            0
        } else {
            receipt.total - receipt.unallocated
        };
        let title = kit::col()
            .child(ltr(number.to_string()))
            .children(cancelled.then(|| kit::status(t("מבוטלת"), Tone::Neutral)))
            .children(waiting.then(|| kit::status(t("ממתינה לדיווח"), Tone::Warn)));
        // One visible action, the harmless one; the rest are behind "…".
        let actions = self.book.clone().map(|book| {
            let source = PrintSource::Receipt(number);
            let done: fn(&mut Self, print_action::Outcome) =
                |this, outcome| this.printed = Some(outcome);
            let copy = (self.db.clone(), book.clone(), source, Mark::Copy);
            let id = ("receipt-copy", u64::from(number));
            let copy = print_action::button(id, ("שמירת העתק", Variant::Subtle), copy, done, cx);
            let original = (self.db.clone(), book, source, Mark::Original);
            let mut items = vec![MenuItem::new(t("שמירת מקור"))];
            if receipt.unallocated > 0 {
                items.push(MenuItem::new(t("סגירת מסמכים")));
            }
            let (view, receipt) = (cx.entity(), receipt.clone());
            let more = kit::more(
                format!("receipt-more-{number}").into(),
                items,
                move |i, _, cx| {
                    view.update(cx, |this, cx| match i {
                        0 => print_action::save(original.clone(), done, cx),
                        _ => this.start(Some(receipt.clone()), cx),
                    })
                },
            );
            kit::row()
                .items_center()
                .gap(px(th::S_4))
                .child(copy)
                .child(more)
        });
        vec![
            title.into_any_element(),
            kit::date(receipt.content.date).into_any_element(),
            cell(t(customer)),
            kit::money(receipt.total).into_any_element(),
            kit::money(allocated).into_any_element(),
            kit::money(receipt.unallocated).into_any_element(),
            div().children(actions).into_any_element(),
        ]
    }

    fn form_body(&self, form: &Form, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let closing = form.closing(cx);
        let failed = form
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t("הקבלה לא נשמרה"), Some(t(e))));
        let leaving = form
            .leaving
            .then(|| doc_new::leaving_banner("הקבלה עוד לא נשמרה"));
        let mut groups = kit::groups().children(failed).children(leaving);
        match &form.existing {
            Some(receipt) => {
                let title = format!("קבלה {}", ltr(receipt.number.to_string()));
                groups = groups.child(kit::stack(vec![
                    kit::setting(t(&title))
                        .sub(t(loaded.name(receipt.content.customer)))
                        .end(div().child(ltr(day(receipt.content.date)))),
                ]));
            }
            None => {
                groups = groups
                    .child(self.header(form, loaded, cx))
                    .children(self.donation_card(form, loaded, cx))
                    .child(self.payments_card(form, cx));
            }
        }
        if form.customer.is_some() && form.donation.is_none() {
            groups = groups.child(self.closing_card(form, &closing, cx));
        }
        let available = form.available(cx);
        let total_label = match form.existing {
            Some(_) => "יתרה לא מוקצית בקבלה",
            None => "סה\"כ הקבלה",
        };
        let value =
            |label: &str, amount: i64| kit::setting(t(label)).end(kit::value(ltr(ils(amount))));
        let over = closing
            .over
            .as_deref()
            .map(|e| kit::banner(Tone::Bad, t(e), None));
        let mut totals = vec![kit::setting(t(total_label)).end(kit::strong(ltr(ils(available))))];
        if form.donation.is_none() {
            totals.push(value("סוגר מסמכים", closing.sum));
            totals.push(value(
                "נשאר ללא הקצאה",
                available.saturating_sub(closing.sum),
            ));
        }
        groups
            .child(kit::stack(totals))
            .children(over)
            .child(kit::note(t(KEYS)))
    }

    fn header(&self, form: &Form, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let date_error = match parse_day(form.date.read(cx).text()) {
            Err(e) => Some(e),
            Ok(None) => Some("תאריך הקבלה הוא שדה חובה".to_owned()),
            Ok(Some(_)) => None,
        };
        let mut rows = vec![
            kit::setting(t("תאריך"))
                .sub(t("יום/חודש/שנה"))
                .err(date_error.map(|e| t(&e)))
                .end(div().w(px(160.)).child(form.date.clone())),
        ];
        let missing = (form.tried && form.customer.is_none())
            .then(|| t(&DocumentError::NoCustomer.to_string()));
        let customer = kit::setting(t("לקוח")).err(missing);
        if let Some(id) = form.customer {
            let change = kit::button("receipt-customer-change", t("החלפה"), Variant::Subtle)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.choose(None, cx);
                    if let Some(form) = &mut this.form {
                        form.land = Some(form.search.focus_handle(cx));
                    }
                }));
            let end = kit::row()
                .items_center()
                .gap(px(th::S_12))
                .child(kit::strong(t(loaded.name(id))))
                .child(change);
            rows.push(customer.end(end));
        } else {
            rows.push(
                customer
                    .sub(t("הקלדה מסננת לפי שם"))
                    .end(div().w(px(260.)).child(form.search.clone())),
            );
            let found: Vec<Stateful<Div>> = self
                .found_customers(cx)
                .into_iter()
                .zip(&form.offers)
                .map(|((id, name), focus)| {
                    doc_new::offer(("receipt-customer", id as u64), t(&name))
                        .track_focus(focus)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.take_customer(id, window, cx)
                        }))
                })
                .collect();
            let none = found
                .is_empty()
                .then(|| kit::small(t("לא נמצא לקוח בשם הזה")));
            rows.push(
                kit::col()
                    .px(px(th::S_8))
                    .py(px(th::S_4))
                    .children(found)
                    .children(none),
            );
        }
        kit::stack(rows)
    }

    /// The donation switch and, when it is on, what the donation receipt states. A book with
    /// no donation receipt type has no such card.
    fn donation_card(&self, form: &Form, loaded: &Loaded, cx: &mut Context<Self>) -> Option<Div> {
        if loaded.donation_types.is_empty() {
            return None;
        }
        let on = form.donation.is_some();
        let switch = kit::toggle("receipt-donation", on)
            .on_click(cx.listener(move |this, _, _, cx| this.set_donation(!on, cx)));
        let mut rows = vec![
            kit::setting(t("קבלת תרומה"))
                .sub(t("בסדרת מספור נפרדת, בלי סגירת מסמכים"))
                .end(switch),
        ];
        if let Some(donation) = &form.donation {
            let types = &loaded.donation_types;
            let selected = types.iter().position(|c| c.code == donation.kind);
            let codes: Vec<u32> = types.iter().map(|c| c.code).collect();
            let view = cx.entity();
            let kind = kit::combo(
                "receipt-donation-type",
                kit::choices(types.iter().map(|c| t(&c.name))),
                selected.unwrap_or(0),
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(form) = &mut this.form
                            && let Some(donation) = &mut form.donation
                        {
                            donation.kind = codes[i];
                            form.failed = None;
                        }
                        cx.notify();
                    })
                },
            );
            // Where the approval stands on the receipt's date, for a section 46 type.
            let status = selected
                .filter(|&i| types[i].section46)
                .and_then(|_| parse_day(form.date.read(cx).text()).ok()?)
                .map(|date| loaded.institution.approval_on(date));
            let words = status.map(|s| t(&s.describe()));
            let refused = status.filter(|s| !s.is_valid()).and(words.clone());
            rows.push(
                kit::setting(t("סוג התרומה"))
                    .sub(words)
                    .err(refused)
                    .end(kind),
            );
            let view = cx.entity();
            let identity = kit::combo(
                "receipt-donor-identity",
                kit::choices(IDENTITIES.map(|(label, _)| t(label))),
                donation.identity,
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(donation) = this.form.as_mut().and_then(|f| f.donation.as_mut())
                        {
                            donation.identity = i;
                        }
                        cx.notify();
                    })
                },
            );
            rows.push(kit::setting(t("זיהוי התורם")).end(identity));
            rows.push(
                kit::setting(t("מטרת התרומה"))
                    .sub(t("לא חובה"))
                    .end(div().w(px(260.)).child(donation.purpose.clone())),
            );
        }
        Some(kit::stack(rows))
    }

    fn payments_card(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let mut card = kit::card().child(kit::heading(t("אמצעי תשלום")));
        for (index, line) in form.payments.iter().enumerate() {
            let id = line.id;
            let text = line.text(cx);
            let view = cx.entity();
            let method = kit::combo(
                format!("receipt-method-{id}"),
                kit::choices(METHODS.map(t)),
                line.method,
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(line) =
                            this.form.as_mut().and_then(|f| f.payments.get_mut(index))
                        {
                            line.method = i;
                        }
                        cx.notify();
                    })
                },
            );
            let remove = (form.payments.len() > 1).then(|| {
                kit::button(
                    ("receipt-line-remove", id),
                    t("הסרה"),
                    Variant::SubtleDanger,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.form {
                        form.payments.retain(|p| p.id != id);
                    }
                    cx.notify();
                }))
            });
            let main = kit::row()
                .items_end()
                .gap(px(th::S_8))
                .child(kit::labelled("אמצעי", div().w(px(180.)).child(method)))
                .child(labelled("סכום ₪", 140., &line.amount))
                .child(div().flex_1())
                .children(remove);
            let cheque = (line.method == CHEQUE).then(|| {
                kit::row()
                    .gap(px(th::S_8))
                    .child(labelled("בנק", 80., &line.bank))
                    .child(labelled("סניף", 80., &line.branch))
                    .child(labelled("מספר צ'ק", 140., &line.number))
                    .child(labelled("תאריך פירעון", 140., &line.due))
            });
            // Before the first save only an amount that is already wrong is pointed out.
            let typed_wrong = !text.amount.is_empty() && parse_agorot(&text.amount).is_err();
            let error = text
                .parse()
                .err()
                .filter(|_| form.tried || typed_wrong)
                .map(|e| kit::small(t(&e)).text_color(th::danger()));
            card = card.child(
                kit::col()
                    .gap(px(th::S_8))
                    .child(main)
                    .children(cheque)
                    .children(error),
            );
        }
        let add = kit::button(
            "receipt-line-add",
            t("הוספת אמצעי תשלום"),
            Variant::Standard,
        )
        .on_click(cx.listener(|this, _, _, cx| this.add_payment(cx)));
        card.child(kit::row().child(add))
    }

    fn closing_card(&self, form: &Form, closing: &Closing, cx: &mut Context<Self>) -> Div {
        let card = kit::card().child(kit::heading(t("סגירת מסמכים פתוחים")));
        if form.open.is_empty() {
            return card.child(kit::fill(kit::small(t(
                "ללקוח אין מסמכים פתוחים, הסכום יירשם לזכותו",
            ))));
        }
        let header = closing_row(
            kit::small(t("מסמך")),
            kit::small(t("תאריך")),
            kit::small(t("יתרה פתוחה")),
            kit::figure(kit::small(t("סכום לסגירה ₪"))),
            kit::small(t("יתרה אחרי")),
            div(),
        );
        let mut card = card.child(header);
        for (index, ((document, field), error)) in form.open.iter().zip(&closing.errors).enumerate()
        {
            let typed = closing
                .allocations
                .iter()
                .find(|a| a.kind == document.kind && a.number == document.number)
                .map_or(0, |a| a.amount);
            let name = format!(
                "{} {}",
                document.kind.label(),
                ltr(document.number.to_string())
            );
            let all = kit::button(("receipt-all", index), t("כל היתרה"), Variant::Subtle)
                .on_click(cx.listener(move |this, _, _, cx| this.fill_balance(index, cx)));
            let row = closing_row(
                div().child(t(&name)),
                kit::date(document.date),
                kit::money(document.balance),
                field.clone(),
                kit::money(document.balance - typed),
                all,
            );
            let error = error
                .as_deref()
                .map(|e| kit::small(t(e)).text_color(th::danger()));
            card = card.child(kit::col().gap(px(th::S_4)).child(row).children(error));
        }
        card
    }
}

fn cell(content: impl Into<gpui::SharedString>) -> AnyElement {
    div().child(content.into()).into_any_element()
}

fn labelled(label: &str, width: f32, field: &Entity<Field>) -> Div {
    kit::labelled(label, div().w(px(width)).child(field.clone()))
}

/// The columns shared by the open documents and their headings.
fn closing_row(
    name: impl IntoElement,
    date: impl IntoElement,
    balance: impl IntoElement,
    amount: impl IntoElement,
    after: impl IntoElement,
    end: impl IntoElement,
) -> Div {
    kit::columns()
        .child(div().flex_1().min_w(px(0.)).child(name))
        .child(div().w(px(88.)).flex_none().child(kit::figure(date)))
        .child(div().w(px(100.)).flex_none().child(kit::figure(balance)))
        .child(div().w(px(112.)).flex_none().child(amount))
        .child(div().w(px(100.)).flex_none().child(kit::figure(after)))
        .child(kit::row().w(px(96.)).flex_none().child(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use auden_core::document::DocumentKind;

    fn invoice(book: &BookDb) -> OpenEntry {
        read(book)
            .unwrap()
            .open
            .into_iter()
            .find(|e| e.kind == DocumentKind::TaxInvoice)
            .unwrap()
    }

    #[test]
    fn closing_more_than_is_due_or_held_is_refused() {
        let open = [OpenDocument {
            kind: DocumentKind::TaxInvoice,
            number: 1,
            date: NaiveDate::default(),
            total: 10_000,
            balance: 8_000,
        }];
        let check = |typed: &str, available| Closing::check(&open, &[typed.to_owned()], available);
        let over_balance = check("90", 20_000);
        assert!(!over_balance.is_valid());
        assert!(
            over_balance.errors[0]
                .as_ref()
                .unwrap()
                .contains("היתרה הפתוחה")
        );
        let over_receipt = check("80", 5_000);
        assert!(!over_receipt.is_valid());
        assert!(over_receipt.over.unwrap().contains("הלא מוקצית"));
        assert!(!check("0", 5_000).is_valid());
        let fine = check("50", 5_000);
        assert!(fine.is_valid());
        assert_eq!(fine.allocations[0].amount, 5_000);
        assert!(check("", 0).allocations.is_empty());
    }

    #[test]
    fn each_method_takes_its_own_fields() {
        let mut line = PayText {
            method: CHEQUE,
            amount: "10".to_owned(),
            ..PayText::default()
        };
        assert_eq!(line.parse(), Err(ReceiptError::ChequeDetails.to_string()));
        (line.bank, line.branch, line.number) = ("12".into(), "640".into(), "7".into());
        assert!(line.parse().is_err());
        line.due = "01/02/2027".into();
        assert!(line.parse().is_ok());
        line.method = 0;
        assert_eq!(line.parse().unwrap().method, PaymentMethod::Cash);
    }

    #[test]
    fn a_saved_receipt_is_listed_and_reduces_the_invoice() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        let before = invoice(&book);
        let content = ReceiptContent {
            date: today,
            customer: before.item.customer,
            notes: String::new(),
            payments: vec![Payment {
                method: PaymentMethod::Cash,
                amount: 700_000,
            }],
        };
        let allocation = Allocation {
            kind: before.kind,
            number: before.number,
            amount: 600_000,
        };
        let receipt = book.add_receipt(&content, &[allocation]).unwrap();
        assert_eq!(
            read(&book).unwrap().receipts,
            std::slice::from_ref(&receipt)
        );
        assert_eq!(receipt.unallocated, 100_000);
        assert_eq!(invoice(&book).item.balance, before.item.balance - 600_000);
    }
}
