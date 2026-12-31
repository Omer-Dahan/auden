//! Supplier expense invoices (חשבוניות הוצאה): the list filtered by supplier and date with its
//! totals, and the form that records one. Saving gives it the next number and posts it to the
//! journal.

use std::path::PathBuf;

use auden_core::account::AccountType;
use auden_core::customer::CardKind;
use auden_core::expense::{
    ExpenseContent, ExpenseError, ExpenseLine, ExpenseTarget, ExpenseTotals, vat_on,
};
use auden_core::money::{format_agorot, parse_agorot};
use auden_core::tax_allocation::ConfirmationNumber;
use auden_store::{BookDb, ExpenseInvoice, StoreError};
use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div,
    prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::Field;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::reports::open_book;
use crate::theme as th;

const LIST_WIDTHS: [f32; 8] = [0.6, 1., 2., 1.1, 1.2, 1.1, 1.2, 1.4];

/// One line as typed.
#[derive(Clone, Default)]
struct LineText {
    description: String,
    account: Option<u32>,
    amount: String,
    /// The VAT printed on the supplier's invoice. Empty means the book's rate.
    vat: String,
}

impl LineText {
    /// Nothing was typed in it; the account has its default.
    fn is_blank(&self) -> bool {
        [&self.description, &self.amount, &self.vat]
            .into_iter()
            .all(|text| text.trim().is_empty())
    }
}

impl LineText {
    /// `account_name` stands in for a description that was left empty.
    fn parse(&self, rate: u32, account_name: &str) -> Result<ExpenseLine, String> {
        let account = self.account.ok_or("יש לבחור חשבון הוצאה")?;
        let amount = parse_agorot(&self.amount).map_err(|e| e.to_string())?;
        let (vat_rate, vat) = if self.vat.trim().is_empty() {
            (rate, vat_on(amount, rate).map_err(|e| e.to_string())?)
        } else {
            let vat = parse_agorot(&self.vat).map_err(|e| e.to_string())?;
            // No VAT at all is an exempt purchase, not a rounding difference.
            (if vat == 0 { 0 } else { rate }, vat)
        };
        let description = match self.description.trim() {
            "" => account_name,
            typed => typed,
        };
        Ok(ExpenseLine {
            description: description.to_owned(),
            target: ExpenseTarget::Account(account),
            amount,
            vat_rate,
            vat,
        })
    }
}

#[derive(Default)]
struct Errors {
    supplier: Option<String>,
    number: Option<String>,
    date: Option<String>,
    allocation: Option<String>,
    /// One entry for every line.
    lines: Vec<Option<String>>,
    /// The invoice as a whole.
    invoice: Option<String>,
}

struct Draft {
    supplier: Option<i64>,
    number: String,
    date: String,
    /// Empty when the supplier's invoice shows none, or not yet.
    allocation: String,
    lines: Vec<LineText>,
}

impl Draft {
    /// The typed allocation number, if any.
    fn number_of_allocation(&self) -> Result<Option<ConfirmationNumber>, String> {
        match self.allocation.trim() {
            "" => Ok(None),
            typed => ConfirmationNumber::parse(typed)
                .map(Some)
                .map_err(|e| e.to_string()),
        }
    }

    fn check(&self, choices: &Choices) -> Result<ExpenseContent, Errors> {
        let mut errors = Errors::default();
        if self.supplier.is_none() {
            errors.supplier = Some("יש לבחור ספק".to_owned());
        }
        if self.number.trim().is_empty() {
            errors.number = Some(ExpenseError::EmptySupplierNumber.to_string());
        }
        let date = match parse_day(&self.date) {
            Ok(Some(date)) => Some(date),
            Ok(None) => {
                errors.date = Some("תאריך החשבונית הוא שדה חובה".to_owned());
                None
            }
            Err(e) => {
                errors.date = Some(e);
                None
            }
        };
        errors.allocation = self.number_of_allocation().err();
        if self.lines.is_empty() {
            errors.invoice = Some(ExpenseError::NoLines.to_string());
        }
        let mut lines = Vec::new();
        for text in &self.lines {
            let name = text.account.map_or("", |code| choices.account_name(code));
            let line = text.parse(choices.vat_rate, name).and_then(|line| {
                // The rules of the core, applied to this line alone so the error sits under it.
                let alone = ExpenseContent {
                    supplier: 0,
                    supplier_number: "-".to_owned(),
                    date: NaiveDate::default(),
                    due: None,
                    scan_path: None,
                    lines: vec![line.clone()],
                };
                alone.validate().map_err(|e| e.to_string())?;
                Ok(line)
            });
            match line {
                Ok(line) => {
                    lines.push(line);
                    errors.lines.push(None);
                }
                Err(e) => errors.lines.push(Some(e)),
            }
        }
        match (self.supplier, date) {
            (Some(supplier), Some(date))
                if errors.number.is_none()
                    && errors.allocation.is_none()
                    && !lines.is_empty()
                    && lines.len() == self.lines.len() =>
            {
                Ok(ExpenseContent {
                    supplier,
                    supplier_number: self.number.trim().to_owned(),
                    date,
                    due: None,
                    scan_path: None,
                    lines,
                })
            }
            _ => Err(errors),
        }
    }

    /// The totals of the lines that can already be read. `None` when they are too large.
    fn totals(&self, choices: &Choices) -> Option<ExpenseTotals> {
        ExpenseContent {
            supplier: 0,
            supplier_number: String::new(),
            date: NaiveDate::default(),
            due: None,
            scan_path: None,
            lines: self
                .lines
                .iter()
                .filter_map(|l| l.parse(choices.vat_rate, "-").ok())
                .collect(),
        }
        .totals()
        .ok()
    }
}

const KEYS: &str = "Enter לשדה הבא, Ctrl+Enter שמירה, Esc ביטול";

/// What the page needs from the book besides the invoices.
struct Choices {
    /// Every card that can have been a supplier, by name, and whether it is active.
    suppliers: Vec<(i64, String, bool)>,
    /// The expense accounts.
    accounts: Vec<(u32, String)>,
    vat_rate: u32,
}

impl Choices {
    fn supplier_name(&self, id: i64) -> &str {
        let found = self.suppliers.iter().find(|s| s.0 == id);
        found.map_or("", |s| s.1.as_str())
    }

    fn account_name(&self, code: u32) -> &str {
        let found = self.accounts.iter().find(|a| a.0 == code);
        found.map_or("", |a| a.1.as_str())
    }

    /// The suppliers a new invoice may come from.
    fn active(&self) -> impl Iterator<Item = &(i64, String, bool)> {
        self.suppliers.iter().filter(|s| s.2)
    }
}

fn read_choices(book: &BookDb) -> Result<Choices, StoreError> {
    let suppliers = book
        .list_customers()?
        .into_iter()
        .filter(|c| c.customer.kind != CardKind::Customer)
        .map(|c| (c.id, c.customer.name, c.customer.active))
        .collect();
    let accounts = book
        .list_accounts()?
        .into_iter()
        .filter(|a| a.kind == AccountType::Expense)
        .map(|a| (a.code, a.name))
        .collect();
    Ok(Choices {
        suppliers,
        accounts,
        vat_rate: book.vat_rate()?,
    })
}

/// Every stored invoice. The store compares ISO text, so the ends keep four digit years.
fn every_invoice(book: &BookDb) -> Result<Vec<ExpenseInvoice>, StoreError> {
    let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap_or_default();
    book.list_expense_invoices(day(0, 1, 1), day(9999, 12, 31))
}

/// Whether the input VAT of the invoice waits for an allocation number from the supplier.
fn missing_number(book: &BookDb, invoice: &ExpenseInvoice) -> Result<bool, StoreError> {
    Ok(invoice.allocation.is_none()
        && book.expense_needs_allocation(invoice.content.date, &invoice.totals)?)
}

/// The invoices of the period and supplier, and their sums; `missing` keeps only those without
/// a required allocation number.
fn listed(
    book: &BookDb,
    supplier: Option<i64>,
    missing: bool,
    from: &str,
    to: &str,
) -> Result<(Vec<ExpenseInvoice>, ExpenseTotals), String> {
    let typed = |text: &str| parse_day(text)?.ok_or_else(|| "יש למלא את התאריך".to_owned());
    let mut invoices = book
        .list_expense_invoices(typed(from)?, typed(to)?)
        .map_err(|e| e.to_string())?;
    invoices.retain(|i| supplier.is_none_or(|s| i.content.supplier == s));
    if missing {
        let mut waiting = Vec::new();
        for invoice in invoices {
            if missing_number(book, &invoice).map_err(|e| e.to_string())? {
                waiting.push(invoice);
            }
        }
        invoices = waiting;
    }
    let sum = |of: fn(&ExpenseTotals) -> i64| {
        invoices
            .iter()
            .try_fold(0_i64, |sum, i| sum.checked_add(of(&i.totals)))
            .ok_or_else(|| ExpenseError::Overflow.to_string())
    };
    let totals = ExpenseTotals {
        subtotal: sum(|t| t.subtotal)?,
        vat: sum(|t| t.vat)?,
        total: sum(|t| t.total)?,
    };
    Ok((invoices, totals))
}

struct LineFields {
    /// Keeps element ids stable when a line above is removed.
    id: u64,
    description: Entity<Field>,
    account: Option<u32>,
    amount: Entity<Field>,
    vat: Entity<Field>,
}

struct Form {
    supplier: Option<i64>,
    number: Entity<Field>,
    date: Entity<Field>,
    allocation: Entity<Field>,
    lines: Vec<LineFields>,
    next_line: u64,
    /// A save was attempted, so every error is shown.
    tried: bool,
    failed: Option<String>,
    /// Cancel was pressed once on a form with something in it.
    leaving: bool,
}

impl Form {
    /// The boxes of the form in the order Enter walks them.
    fn boxes(&self, cx: &App) -> Vec<FocusHandle> {
        let lines = self
            .lines
            .iter()
            .flat_map(|l| [&l.description, &l.amount, &l.vat]);
        [&self.number, &self.date, &self.allocation]
            .into_iter()
            .chain(lines)
            .map(|f| f.focus_handle(cx))
            .collect()
    }

    /// Something was typed that leaving would lose.
    fn dirty(&self, cx: &App) -> bool {
        let draft = self.draft(cx);
        draft.supplier.is_some()
            || !draft.number.is_empty()
            || !draft.allocation.is_empty()
            || draft.lines.iter().any(|l| !l.is_blank())
    }

    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        Draft {
            supplier: self.supplier,
            number: text(&self.number),
            date: text(&self.date),
            allocation: text(&self.allocation),
            lines: self
                .lines
                .iter()
                .map(|l| LineText {
                    description: text(&l.description),
                    account: l.account,
                    amount: text(&l.amount),
                    vat: text(&l.vat),
                })
                .collect(),
        }
    }
}

struct Numbering {
    invoice: u32,
    field: Entity<Field>,
    failed: Option<String>,
}

pub struct Expenses {
    db: PathBuf,
    book: Option<String>,
    choices: Result<Choices, String>,
    /// The supplier the list is narrowed to.
    supplier: Option<i64>,
    /// Only the invoices missing an allocation number.
    missing: bool,
    from: Entity<Field>,
    to: Entity<Field>,
    form: Option<Form>,
    /// The listed invoice whose allocation number is being typed.
    numbering: Option<Numbering>,
    /// The number of the invoice that was just recorded.
    saved: Option<u32>,
    /// What the new form is drawn in: the focus lands on its first control.
    area: FocusHandle,
    landing: bool,
}

fn new_field(latin: bool, text: &str, cx: &mut Context<Expenses>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    field.update(cx, |f, cx| f.set(text, cx));
    // Typing changes the totals and the list.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Expenses {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        let mut this = Expenses {
            db,
            book,
            choices: Err(String::new()),
            supplier: None,
            missing: false,
            from: new_field(true, &day(new_year), cx),
            to: new_field(true, &day(today), cx),
            form: None,
            numbering: None,
            saved: None,
            area: cx.focus_handle(),
            landing: false,
        };
        this.reload();
        this
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    fn reload(&mut self) {
        self.choices = self
            .open()
            .and_then(|book| read_choices(&book).map_err(|e| e.to_string()));
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.numbering = None;
        self.saved = None;
        self.reload();
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.supplier = None;
        self.missing = false;
        self.visit(cx);
    }

    pub fn scroll_id(&self) -> &'static str {
        if self.form.is_some() {
            "expenses-new"
        } else {
            "expenses"
        }
    }

    /// The book holds no expense invoice at all, whatever the filter says.
    fn stored_none(&self) -> bool {
        self.open()
            .is_ok_and(|book| every_invoice(&book).is_ok_and(|all| all.is_empty()))
    }

    /// Every supplier, from the first stored invoice to the last: the list asks for both dates.
    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.supplier = None;
        self.missing = false;
        let all = self.open().ok().and_then(|book| every_invoice(&book).ok());
        self.span(all.iter().flatten().map(|i| i.content.date).collect(), cx);
    }

    /// Sets the period to run from the first of `dates` to the last.
    fn span(&mut self, dates: Vec<NaiveDate>, cx: &mut Context<Self>) {
        if let (Some(&first), Some(&last)) = (dates.iter().min(), dates.iter().max()) {
            self.from.update(cx, |f, cx| f.set(&day(first), cx));
            self.to.update(cx, |f, cx| f.set(&day(last), cx));
        }
        cx.notify();
    }

    /// The list of the invoices missing an allocation number, of any supplier and date.
    pub fn show_missing(&mut self, cx: &mut Context<Self>) {
        self.supplier = None;
        self.missing = true;
        let dates = self.open().ok().and_then(|book| {
            let all = every_invoice(&book).ok()?;
            let waiting = all
                .iter()
                .filter(|i| missing_number(&book, i).is_ok_and(|missing| missing));
            Some(waiting.map(|i| i.content.date).collect())
        });
        self.span(dates.unwrap_or_default(), cx);
    }

    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.numbering = None;
        self.saved = None;
        let today = day(chrono::Local::now().date_naive());
        self.form = Some(Form {
            supplier: None,
            number: new_field(true, "", cx),
            date: new_field(true, &today, cx),
            allocation: new_field(true, "", cx),
            lines: Vec::new(),
            next_line: 0,
            tried: false,
            failed: None,
            leaving: false,
        });
        self.landing = true;
        self.add_line(cx);
    }

    pub fn take_land(&mut self) -> Option<FocusHandle> {
        std::mem::take(&mut self.landing).then(|| self.area.clone())
    }

    /// Enter in a box goes to the next one; on the last it opens another line.
    fn next_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = &self.form else {
            return false;
        };
        let boxes = form.boxes(cx);
        let on_last = boxes.last().is_some_and(|f| f.is_focused(window));
        let filled = form.draft(cx).lines.last().is_some_and(|l| !l.is_blank());
        if !(on_last && filled) {
            return doc_new::walk_boxes(&boxes, window, cx);
        }
        self.add_line(cx);
        if let Some(line) = self.form.as_ref().and_then(|f| f.lines.last()) {
            doc_new::focus_on(&line.description.focus_handle(cx), window, cx);
        }
        true
    }

    /// The keys of the form that act before the focused control sees them.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_none() {
            if self.numbering.is_some()
                && matches!(doc_new::form_key(event, cx), Some(FormKey::Next))
            {
                self.save_allocation(cx);
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                self.save(cx);
                true
            }
            Some(FormKey::Next) => self.next_box(window, cx),
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() && doc_new::is_escape(event) {
            self.cancel(cx);
            cx.stop_propagation();
        } else if self.numbering.is_some() && doc_new::is_escape(event) {
            self.numbering = None;
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn start_numbering(
        &mut self,
        invoice: u32,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        kit::close_menu();
        self.saved = None;
        let field = new_field(true, current, cx);
        doc_new::focus_on(&field.focus_handle(cx), window, cx);
        self.numbering = Some(Numbering {
            invoice,
            field,
            failed: None,
        });
        cx.notify();
    }

    fn save_allocation(&mut self, cx: &mut Context<Self>) {
        let book = self.open();
        let Some(numbering) = &mut self.numbering else {
            return;
        };
        let typed = numbering.field.read(cx).text().to_owned();
        let stored = ConfirmationNumber::parse(&typed)
            .map_err(|e| e.to_string())
            .and_then(|number| {
                book?
                    .set_expense_allocation(numbering.invoice, &number)
                    .map_err(|e| e.to_string())
            });
        match stored {
            Ok(()) => self.numbering = None,
            Err(e) => numbering.failed = Some(e),
        }
        cx.notify();
    }

    fn numbering_card(&self, numbering: &Numbering, cx: &mut Context<Self>) -> Div {
        let title = format!(
            "מספר הקצאה לחשבונית הוצאה {}",
            ltr(numbering.invoice.to_string())
        );
        let save = kit::button("expense-allocation-save", t("שמירה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save_allocation(cx)));
        let cancel = kit::button("expense-allocation-cancel", t("ביטול"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| {
                this.numbering = None;
                cx.notify();
            }));
        let row = kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(div().w(px(240.)).child(numbering.field.clone()))
            .child(save)
            .child(cancel);
        let failed = numbering
            .failed
            .as_deref()
            .map(|e| kit::small(t(e)).text_color(th::danger()));
        kit::card()
            .gap(px(th::S_8))
            .child(kit::strong(t(&title)))
            .child(row)
            .children(failed)
    }

    /// Back to the list. A form with something in it asks for a second press.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        match &mut self.form {
            Some(form) if !form.leaving && form.dirty(cx) => form.leaving = true,
            _ => self.form = None,
        }
        cx.notify();
    }

    fn add_line(&mut self, cx: &mut Context<Self>) {
        let account = self
            .choices
            .as_ref()
            .ok()
            .and_then(|c| c.accounts.first())
            .map(|a| a.0);
        let description = new_field(false, "", cx);
        let amount = new_field(true, "", cx);
        let vat = new_field(true, "", cx);
        if let Some(form) = &mut self.form {
            form.lines.push(LineFields {
                id: form.next_line,
                description,
                account,
                amount,
                vat,
            });
            form.next_line += 1;
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let book = self.open();
        let (Some(form), Ok(choices)) = (&mut self.form, &self.choices) else {
            return;
        };
        // A row opened and left empty is not part of the invoice.
        let blank: Vec<u64> = form
            .lines
            .iter()
            .zip(form.draft(cx).lines)
            .filter(|(_, text)| text.is_blank())
            .map(|(line, _)| line.id)
            .collect();
        if blank.len() < form.lines.len() {
            form.lines.retain(|l| !blank.contains(&l.id));
        }
        form.tried = true;
        form.failed = None;
        cx.notify();
        let Ok(content) = form.draft(cx).check(choices) else {
            return;
        };
        let Ok(allocation) = form.draft(cx).number_of_allocation() else {
            return;
        };
        let added = book.and_then(|book| {
            book.add_numbered_expense_invoice(&content, allocation.as_ref())
                .map_err(|e| e.to_string())
        });
        match added {
            Ok(invoice) => {
                self.form = None;
                self.saved = Some(invoice.number);
                self.reveal(invoice.content.supplier, invoice.content.date, cx);
            }
            Err(e) => form.failed = Some(e),
        }
    }

    /// Widens the filters so that an invoice of this supplier and date is listed.
    fn reveal(&mut self, supplier: i64, date: NaiveDate, cx: &mut Context<Self>) {
        self.missing = false;
        if self.supplier.is_some_and(|s| s != supplier) {
            self.supplier = None;
        }
        for (field, is_from) in [(&self.from, true), (&self.to, false)] {
            let outside = match parse_day(field.read(cx).text()) {
                Ok(Some(bound)) if is_from => date < bound,
                Ok(Some(bound)) => date > bound,
                _ => true,
            };
            if outside {
                field.update(cx, |f, cx| f.set(&day(date), cx));
            }
        }
    }

    /// `AUDEN_DIALOG=new|new-filled|new-saved`: opens the form, types an invoice into it and
    /// saves it.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        if !matches!(step, "new" | "new-filled" | "new-saved") {
            return;
        }
        self.start_new(cx);
        if step == "new" {
            return;
        }
        self.add_line(cx);
        let (Some(form), Ok(choices)) = (&mut self.form, &self.choices) else {
            return;
        };
        form.supplier = choices.active().next().map(|s| s.0);
        form.number.update(cx, |f, cx| f.set("7741", cx));
        let samples = [("לוחות אלון", "1250"), ("", "480.50")];
        for (index, (line, (description, amount))) in form.lines.iter_mut().zip(samples).enumerate()
        {
            line.description.update(cx, |f, cx| f.set(description, cx));
            line.amount.update(cx, |f, cx| f.set(amount, cx));
            if let Some(account) = choices.accounts.get(index) {
                line.account = Some(account.0);
            }
        }
        if step == "new-saved" {
            self.save(cx);
        }
    }

    /// The page's accent button, or cancel and save while the form is open.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.choices.as_ref().ok()?;
        if self.form.is_none() {
            // With no invoice yet the empty state holds the screen's one action.
            if self.stored_none() {
                return None;
            }
            let new = kit::button("expense-new", t("חשבונית הוצאה חדשה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
            return Some(new.into_any_element());
        }
        let leaving = self.form.as_ref().is_some_and(|f| f.leaving);
        let (label, variant) = if leaving {
            ("יציאה בלי שמירה", Variant::DangerQuiet)
        } else {
            ("ביטול", Variant::Standard)
        };
        let cancel = kit::button("expense-cancel", t(label), variant)
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)));
        let save = kit::button("expense-save", t("שמירה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let buttons = kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(cancel)
            .child(save);
        Some(buttons.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "חשבוניות ההוצאה יופיעו אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Tag, why));
        }
        match &self.choices {
            Err(e) => kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את ספר העסק"), Some(t(e))),
            Ok(choices) => match &self.form {
                Some(form) => self.form_body(form, choices, cx),
                None => self.list_body(choices, cx),
            },
        }
    }

    fn list_body(&self, choices: &Choices, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let ids: Vec<Option<i64>> = std::iter::once(None)
            .chain(choices.suppliers.iter().map(|s| Some(s.0)))
            .collect();
        let names =
            std::iter::once(t("כל הספקים")).chain(choices.suppliers.iter().map(|s| t(&s.1)));
        let selected = ids.iter().position(|&id| id == self.supplier).unwrap_or(0);
        let supplier = kit::combo(
            "expense-filter",
            kit::choices(names),
            selected,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.supplier = ids[i];
                    this.saved = None;
                    cx.notify();
                })
            },
        );
        let view = cx.entity();
        let waiting = kit::combo(
            "expense-allocation-filter",
            kit::choices(vec![t("כל החשבוניות"), t("חסר מספר")]),
            usize::from(self.missing),
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.missing = i == 1;
                    this.saved = None;
                    cx.notify();
                })
            },
        );
        let dated = |label: &str, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(140.)).child(field.clone()))
        };
        let filters = kit::filter_bar()
            .child(kit::labelled("ספק", div().child(supplier)))
            .child(kit::labelled("הקצאה", div().child(waiting)))
            .child(dated("מתאריך", &self.from))
            .child(dated("עד תאריך", &self.to));
        let saved = self.saved.map(|number| {
            let title = format!("חשבונית הוצאה {} נשמרה", ltr(number.to_string()));
            kit::saved(t(&title), None)
        });
        let groups = kit::groups()
            .children(saved)
            .child(kit::card().child(filters))
            .children(
                self.numbering
                    .as_ref()
                    .map(|numbering| self.numbering_card(numbering, cx)),
            );
        let found = self.open().and_then(|book| {
            listed(
                &book,
                self.supplier,
                self.missing,
                self.from.read(cx).text(),
                self.to.read(cx).text(),
            )
        });
        match found {
            Err(e) => groups.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את הרשימה"),
                Some(t(&e)),
            )),
            Ok((invoices, _)) if invoices.is_empty() && self.stored_none() => {
                let first = kit::button(
                    "expenses-first",
                    t("קליטת חשבונית ראשונה"),
                    Variant::Primary,
                )
                .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
                groups.child(kit::empty_state(
                    Icon::Tag,
                    t("עדיין לא נקלטו חשבוניות הוצאה"),
                    Some(first),
                ))
            }
            Ok((invoices, _)) if invoices.is_empty() => {
                let clear = kit::clear_filter("expenses-clear")
                    .on_click(cx.listener(|this, _, _, cx| this.clear_filter(cx)));
                groups.child(kit::no_results(
                    t("אין חשבוניות הוצאה שמתאימות לסינון"),
                    clear,
                ))
            }
            Ok((invoices, totals)) => groups.child(
                // Not `kit::col`: the table takes the whole width.
                div()
                    .flex()
                    .flex_col()
                    .gap(px(th::S_4))
                    .child(grid(choices, &invoices, totals, cx))
                    .child(kit::note(t(
                        "עוסק פטור אינו מנכה מע\"מ תשומות, והמע\"מ נרשם בחשבון ההוצאה",
                    ))),
            ),
        }
    }

    fn form_body(&self, form: &Form, choices: &Choices, cx: &mut Context<Self>) -> Div {
        let draft = form.draft(cx);
        let mut errors = draft.check(choices).err().unwrap_or_default();
        if !form.tried {
            // Before the first save only what was typed and is already wrong.
            errors.supplier = None;
            errors.number = None;
            errors.invoice = None;
            for (error, line) in errors.lines.iter_mut().zip(&draft.lines) {
                if line.amount.is_empty() {
                    *error = None;
                }
            }
        }
        let failed = form
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t("החשבונית לא נשמרה"), Some(t(e))));
        let leaving = form
            .leaving
            .then(|| doc_new::leaving_banner("החשבונית עוד לא נשמרה"));
        let unnumbered = draft.allocation.trim().is_empty()
            && draft.totals(choices).is_some_and(|totals| {
                parse_day(&draft.date).ok().flatten().is_some_and(|date| {
                    self.open().is_ok_and(|book| {
                        book.expense_needs_allocation(date, &totals)
                            .unwrap_or(false)
                    })
                })
            });
        let warning = unnumbered.then(|| {
            kit::banner(
                Tone::Warn,
                t("הסכום מעל הסף ואין מספר הקצאה"),
                Some(t("אפשר לשמור עכשיו ולהוסיף את המספר מהרשימה כשיגיע")),
            )
        });
        kit::groups()
            .track_focus(&self.area)
            .children(failed)
            .children(leaving)
            .child(self.header(form, choices, &errors, cx))
            .child(self.lines_card(form, choices, &draft, &errors, cx))
            .child(totals_card(draft.totals(choices)))
            .children(warning)
            .child(kit::note(t(KEYS)))
    }

    fn header(
        &self,
        form: &Form,
        choices: &Choices,
        errors: &Errors,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = cx.entity();
        let ids: Vec<Option<i64>> = std::iter::once(None)
            .chain(choices.active().map(|s| Some(s.0)))
            .collect();
        let names = std::iter::once(t("בחירת ספק")).chain(choices.active().map(|s| t(&s.1)));
        let selected = ids.iter().position(|&id| id == form.supplier).unwrap_or(0);
        let supplier = kit::combo(
            "expense-supplier",
            kit::choices(names),
            selected,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    if let Some(form) = &mut this.form {
                        form.supplier = ids[i];
                    }
                    cx.notify();
                })
            },
        );
        let mut who = kit::setting(t("ספק")).err(errors.supplier.as_deref().map(t));
        if choices.active().next().is_none() {
            who = who.sub(t("אין ספקים בספר, מוסיפים כרטיס במסך הלקוחות"));
        }
        kit::stack(vec![
            who.end(supplier),
            kit::setting(t("מספר החשבונית אצל הספק"))
                .err(errors.number.as_deref().map(t))
                .end(div().w(px(160.)).child(form.number.clone())),
            kit::setting(t("תאריך החשבונית"))
                .sub(t("יום/חודש/שנה"))
                .err(errors.date.as_deref().map(t))
                .end(div().w(px(160.)).child(form.date.clone())),
            kit::setting(t("מספר הקצאה"))
                .sub(t("כפי שמופיע בחשבונית הספק, אפשר להוסיף גם אחר כך"))
                .err(errors.allocation.as_deref().map(t))
                .end(div().w(px(240.)).child(form.allocation.clone())),
        ])
    }

    fn lines_card(
        &self,
        form: &Form,
        choices: &Choices,
        draft: &Draft,
        errors: &Errors,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = line_row(
            kit::small(t("חשבון הוצאה")),
            kit::small(t("תיאור")),
            kit::figure(kit::small(t("לפני מע\"מ ₪"))),
            kit::figure(kit::small(t("מע\"מ ₪"))),
            kit::figure(kit::small(t("סה\"כ שורה"))),
            div(),
        );
        let rate = format!(
            "שדה מע\"מ ריק מחושב לפי שיעור הספר, {}",
            ltr(percent(choices.vat_rate))
        );
        let mut card = kit::card().gap(px(th::S_8)).child(header);
        for (index, (line, text)) in form.lines.iter().zip(&draft.lines).enumerate() {
            let id = line.id;
            let view = cx.entity();
            let codes: Vec<u32> = choices.accounts.iter().map(|a| a.0).collect();
            let selected = codes.iter().position(|&c| Some(c) == line.account);
            let account = kit::combo(
                format!("expense-account-{id}"),
                kit::choices(choices.accounts.iter().map(|a| t(&a.1))),
                selected.unwrap_or(0),
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        let lines = this.form.iter_mut().flat_map(|f| &mut f.lines);
                        for line in lines.filter(|l| l.id == id) {
                            line.account = codes.get(i).copied();
                        }
                        cx.notify();
                    })
                },
            );
            let parsed = text.parse(choices.vat_rate, "-").ok();
            let total = parsed
                .as_ref()
                .and_then(|l| l.amount.checked_add(l.vat))
                .map(|total| ltr(ils(total)))
                .unwrap_or_default();
            let remove = kit::button(
                ("expense-line-remove", id),
                t("הסרה"),
                Variant::SubtleDanger,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = &mut this.form {
                    form.lines.retain(|l| l.id != id);
                }
                cx.notify();
            }));
            let row = line_row(
                account,
                line.description.clone(),
                line.amount.clone(),
                line.vat.clone(),
                div().child(total),
                remove,
            );
            let error = errors
                .lines
                .get(index)
                .and_then(Option::as_deref)
                .map(|e| kit::small(t(e)).text_color(th::danger()));
            card = card.child(kit::col().gap(px(th::S_4)).child(row).children(error));
        }
        let add = kit::button("expense-line-add", t("הוספת שורה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.add_line(cx)));
        let none = errors
            .invoice
            .as_deref()
            .or(choices
                .accounts
                .is_empty()
                .then_some("אין בספר חשבון הוצאה"))
            .map(|e| kit::fill(kit::small(t(e))).text_color(th::danger()));
        card.children(none)
            .child(kit::note(t(&rate)))
            .child(kit::row().child(add))
    }
}

/// Basis points as a percentage.
fn percent(rate: u32) -> String {
    let rate = format_agorot(rate.into());
    format!("{}%", rate.trim_end_matches('0').trim_end_matches('.'))
}

/// The columns shared by the lines and their headings.
fn line_row(
    account: impl IntoElement,
    description: impl IntoElement,
    amount: impl IntoElement,
    vat: impl IntoElement,
    total: impl IntoElement,
    end: impl IntoElement,
) -> Div {
    kit::columns()
        .child(div().w(px(176.)).flex_none().child(account))
        .child(div().flex_1().min_w(px(0.)).child(description))
        .child(div().w(px(104.)).flex_none().child(amount))
        .child(div().w(px(88.)).flex_none().child(vat))
        .child(div().w(px(104.)).flex_none().child(kit::figure(total)))
        .child(kit::row().w(px(64.)).flex_none().child(end))
}

fn totals_card(totals: Option<ExpenseTotals>) -> Div {
    let amount = |of: fn(ExpenseTotals) -> i64| {
        totals.map_or_else(|| ExpenseError::Overflow.to_string(), |v| ltr(ils(of(v))))
    };
    let value = |label: &str, text: String| {
        kit::setting(t(label)).end(kit::para(t(&text)).text_color(th::ink()))
    };
    kit::stack(vec![
        value("סכום לפני מע\"מ", amount(|v| v.subtotal)),
        value("מע\"מ תשומות", amount(|v| v.vat)),
        kit::setting(t("סה\"כ לתשלום")).end(kit::strong(t(&amount(|v| v.total)))),
    ])
}

/// The invoices, with a last row of sums.
fn grid(
    choices: &Choices,
    invoices: &[ExpenseInvoice],
    totals: ExpenseTotals,
    cx: &mut Context<Expenses>,
) -> Div {
    let headers = [
        "מספר",
        "תאריך",
        "ספק",
        "אצל הספק",
        "לפני מע\"מ",
        "מע\"מ תשומות",
        "סה\"כ",
        "מספר הקצאה",
    ]
    .map(t)
    .to_vec();
    let cell = |text: String| div().child(t(&text)).into_any_element();
    let mut rows: Vec<Vec<AnyElement>> = invoices
        .iter()
        .map(|i| {
            vec![
                cell(ltr(i.number.to_string())),
                kit::date(i.content.date).into_any_element(),
                cell(choices.supplier_name(i.content.supplier).to_owned()),
                cell(ltr(&i.content.supplier_number)),
                kit::money(i.totals.subtotal).into_any_element(),
                kit::money(i.totals.vat).into_any_element(),
                kit::money(i.totals.total).into_any_element(),
                allocation_button(i, cx),
            ]
        })
        .collect();
    let sum = |text: String| kit::strong(t(&text)).into_any_element();
    rows.push(vec![
        sum("סה\"כ".to_owned()),
        cell(String::new()),
        cell(String::new()),
        cell(String::new()),
        sum(ltr(ils(totals.subtotal))),
        sum(ltr(ils(totals.vat))),
        sum(ltr(ils(totals.total))),
        cell(String::new()),
    ]);
    kit::table(headers, &LIST_WIDTHS, &[1, 4, 5, 6], rows)
}

/// The number of a listed invoice, which also opens it for typing.
fn allocation_button(invoice: &ExpenseInvoice, cx: &mut Context<Expenses>) -> AnyElement {
    let number = invoice.number;
    let current = invoice
        .allocation
        .as_ref()
        .map_or_else(String::new, |n| n.as_str().to_owned());
    let label = if current.is_empty() {
        t("הזנה")
    } else {
        t(&ltr(&current))
    };
    kit::button(("expense-allocation", number), label, Variant::Standard)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.start_numbering(number, &current, window, cx);
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(account: u32, amount: &str, vat: &str) -> LineText {
        LineText {
            description: String::new(),
            account: Some(account),
            amount: amount.to_owned(),
            vat: vat.to_owned(),
        }
    }

    fn demo() -> (tempfile::TempDir, BookDb) {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open_book(&source.db, &source.book.unwrap()).unwrap();
        (dir, book)
    }

    #[test]
    fn what_is_wrong_is_said_where_it_is() {
        let (_dir, book) = demo();
        let choices = read_choices(&book).unwrap();
        let account = choices.accounts[0].0;
        let draft = Draft {
            supplier: None,
            number: " ".to_owned(),
            date: String::new(),
            allocation: "12".to_owned(),
            lines: vec![line(account, "100", "30"), line(account, "0", "")],
        };
        let errors = draft.check(&choices).unwrap_err();
        assert_eq!(errors.supplier.unwrap(), "יש לבחור ספק");
        assert_eq!(
            errors.number.unwrap(),
            ExpenseError::EmptySupplierNumber.to_string()
        );
        assert!(errors.date.is_some());
        assert!(errors.allocation.is_some());
        assert!(errors.lines[0].as_ref().unwrap().contains("18.00"));
        assert_eq!(
            errors.lines[1].as_ref().unwrap(),
            &ExpenseError::NonPositiveAmount.to_string()
        );
    }

    #[test]
    fn a_saved_form_is_listed_with_its_total() {
        let (_dir, book) = demo();
        let choices = read_choices(&book).unwrap();
        let supplier = choices.active().next().unwrap().0;
        let draft = Draft {
            supplier: Some(supplier),
            number: "7741".to_owned(),
            date: "28/12/2026".to_owned(),
            allocation: String::new(),
            lines: vec![
                line(choices.accounts[0].0, "1250", ""),
                line(choices.accounts[1].0, "100", "0"),
            ],
        };
        let content = draft.check(&choices).ok().unwrap();
        let added = book.add_expense_invoice(&content).unwrap();
        let (invoices, totals) =
            listed(&book, Some(supplier), false, "01/01/2026", "28/12/2026").unwrap();
        assert_eq!(invoices, [added]);
        assert_eq!(
            (totals.subtotal, totals.vat, totals.total),
            (135_000, 22_500, 157_500)
        );
        let (none, _) = listed(
            &book,
            Some(supplier + 100),
            false,
            "01/01/2026",
            "28/12/2026",
        )
        .unwrap();
        assert!(none.is_empty());
    }
}
