//! Paying a supplier by cheque (קליטת תשלום לספק): the form, and the supplier's open invoices
//! that the payment closes, the earliest due first.

use std::path::PathBuf;

use auden_core::customer::CardKind;
use auden_core::money::parse_agorot;
use auden_store::{BookDb, OpenInvoice, SupplierPayment};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div,
    prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::Field;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::reports::open_book;

const KEYS: &str = "Enter לשדה הבא, Ctrl+Enter קליטה, Esc ניקוי הטופס";
const WIDTHS: [f32; 5] = [0.8, 1.2, 1., 1.2, 1.2];

/// The form as typed.
struct Draft {
    supplier: Option<i64>,
    date: String,
    amount: String,
    bank: String,
    branch: String,
    number: String,
    due: String,
}

#[derive(Default)]
struct Errors {
    supplier: Option<String>,
    date: Option<String>,
    amount: Option<String>,
    bank: Option<String>,
    branch: Option<String>,
    number: Option<String>,
    due: Option<String>,
}

/// A whole number above zero.
fn digits<T: std::str::FromStr + PartialOrd + Default>(
    text: &str,
    error: &mut Option<String>,
) -> Option<T> {
    let value = text.trim().parse().ok().filter(|v| *v > T::default());
    if value.is_none() {
        *error = Some("יש למלא מספר".to_owned());
    }
    value
}

impl Draft {
    fn check(&self) -> Result<SupplierPayment, Errors> {
        let mut errors = Errors::default();
        if self.supplier.is_none() {
            errors.supplier = Some("יש לבחור ספק".to_owned());
        }
        let date = match parse_day(&self.date) {
            Ok(Some(date)) => Some(date),
            Ok(None) => {
                errors.date = Some("תאריך התשלום הוא שדה חובה".to_owned());
                None
            }
            Err(e) => {
                errors.date = Some(e);
                None
            }
        };
        let amount = match parse_agorot(&self.amount) {
            Ok(amount) if amount > 0 => Some(amount),
            Ok(_) => {
                errors.amount = Some("הסכום חייב להיות גדול מאפס".to_owned());
                None
            }
            Err(e) => {
                errors.amount = Some(e.to_string());
                None
            }
        };
        let bank = digits::<u32>(&self.bank, &mut errors.bank);
        let branch = digits::<u32>(&self.branch, &mut errors.branch);
        let number = digits::<u64>(&self.number, &mut errors.number);
        // An empty due date is a cheque for the day it was written.
        let due = match parse_day(&self.due) {
            Ok(due) => due.or(date),
            Err(e) => {
                errors.due = Some(e);
                None
            }
        };
        match (self.supplier, date, amount, bank, branch, number, due) {
            (
                Some(supplier),
                Some(date),
                Some(amount),
                Some(bank),
                Some(branch),
                Some(cheque_number),
                Some(due),
            ) => Ok(SupplierPayment {
                supplier,
                date,
                amount,
                bank,
                branch,
                cheque_number,
                due,
            }),
            _ => Err(errors),
        }
    }
}

struct Fields {
    date: Entity<Field>,
    amount: Entity<Field>,
    bank: Entity<Field>,
    branch: Entity<Field>,
    number: Entity<Field>,
    due: Entity<Field>,
}

pub struct SupplierPayments {
    db: PathBuf,
    book: Option<String>,
    /// The active supplier cards, by name.
    suppliers: Result<Vec<(i64, String)>, String>,
    supplier: Option<i64>,
    fields: Fields,
    /// A save was attempted, so every error is shown.
    tried: bool,
    failed: Option<String>,
    /// What to say about the payment that was just recorded.
    saved: Option<String>,
    /// Escape was pressed once on a form with something in it.
    leaving: bool,
    /// What the form is drawn in: the focus lands on its first control.
    area: FocusHandle,
    landing: bool,
}

fn new_field(text: &str, cx: &mut Context<SupplierPayments>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(true, cx));
    field.update(cx, |f, cx| f.set(text, cx));
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

fn today() -> String {
    day(chrono::Local::now().date_naive())
}

impl SupplierPayments {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let fields = Fields {
            date: new_field(&today(), cx),
            amount: new_field("", cx),
            bank: new_field("", cx),
            branch: new_field("", cx),
            number: new_field("", cx),
            due: new_field("", cx),
        };
        let mut this = SupplierPayments {
            db,
            book,
            suppliers: Err(String::new()),
            supplier: None,
            fields,
            tried: false,
            failed: None,
            saved: None,
            leaving: false,
            area: cx.focus_handle(),
            landing: true,
        };
        this.reload();
        this
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    fn reload(&mut self) {
        self.suppliers = self.open().and_then(|book| {
            let cards = book.list_customers().map_err(|e| e.to_string())?;
            Ok(cards
                .into_iter()
                .filter(|c| c.customer.kind != CardKind::Customer && c.customer.active)
                .map(|c| (c.id, c.customer.name))
                .collect())
        });
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        let f = &self.fields;
        for field in [&f.amount, &f.bank, &f.branch, &f.number, &f.due] {
            field.update(cx, |f, cx| f.set("", cx));
        }
        f.date.update(cx, |f, cx| f.set(&today(), cx));
        self.supplier = None;
        self.tried = false;
        self.failed = None;
        self.leaving = false;
        self.landing = true;
    }

    pub fn take_land(&mut self) -> Option<FocusHandle> {
        std::mem::take(&mut self.landing).then(|| self.area.clone())
    }

    /// Something was typed that clearing would lose.
    pub(crate) fn dirty(&self, cx: &gpui::App) -> bool {
        let f = &self.fields;
        self.supplier.is_some()
            || [&f.amount, &f.bank, &f.branch, &f.number, &f.due]
                .into_iter()
                .any(|field| !field.read(cx).text().is_empty())
    }

    /// The keys of the form that act before the focused control sees them.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                self.save(cx);
                true
            }
            Some(FormKey::Next) => {
                let f = &self.fields;
                let boxes = [&f.date, &f.amount, &f.bank, &f.branch, &f.number, &f.due]
                    .map(|field| field.focus_handle(cx));
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// Empties the form; with something in it, on the second press.
    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !doc_new::is_escape(event) || !self.dirty(cx) {
            return;
        }
        if self.leaving {
            self.clear(cx);
        } else {
            self.leaving = true;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.clear(cx);
        self.saved = None;
        self.reload();
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.visit(cx);
    }

    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        Draft {
            supplier: self.supplier,
            date: text(&self.fields.date),
            amount: text(&self.fields.amount),
            bank: text(&self.fields.bank),
            branch: text(&self.fields.branch),
            number: text(&self.fields.number),
            due: text(&self.fields.due),
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.tried = true;
        self.failed = None;
        self.saved = None;
        cx.notify();
        let Ok(payment) = self.draft(cx).check() else {
            return;
        };
        let recorded = self
            .open()
            .and_then(|book| book.pay_supplier(&payment).map_err(|e| e.to_string()));
        match recorded {
            Ok(recorded) => {
                let withheld = match recorded.withheld {
                    0 => String::new(),
                    withheld => format!(
                        " · נוכה מס במקור {}, סכום הצ'ק {}",
                        ltr(ils(withheld)),
                        ltr(ils(payment.amount - withheld))
                    ),
                };
                let invoices: Vec<String> = recorded
                    .closed
                    .iter()
                    .map(|(number, _)| ltr(number.to_string()))
                    .collect();
                self.clear(cx);
                self.saved = Some(format!(
                    "תשלום {} נקלט על חשבוניות הוצאה {}{withheld}",
                    ltr(recorded.number.to_string()),
                    invoices.join(", ")
                ));
            }
            Err(e) => self.failed = Some(e),
        }
    }

    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.suppliers.as_ref().ok()?;
        let save = kit::button("payment-save", t("קליטת התשלום"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        Some(save.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "תשלום לספק נקלט אחרי בחירת עסק";
            return div().child(kit::no_business(Icon::Tag, why));
        }
        let suppliers = match &self.suppliers {
            Ok(suppliers) => suppliers,
            Err(e) => {
                return kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את ספר העסק"), Some(t(e)));
            }
        };
        let mut errors = self.draft(cx).check().err().unwrap_or_default();
        if !self.tried {
            errors = Errors::default();
        }
        let view = cx.entity();
        let ids: Vec<Option<i64>> = std::iter::once(None)
            .chain(suppliers.iter().map(|s| Some(s.0)))
            .collect();
        let names = std::iter::once(t("בחירת ספק")).chain(suppliers.iter().map(|s| t(&s.1)));
        let selected = ids.iter().position(|&id| id == self.supplier).unwrap_or(0);
        let supplier = kit::combo(
            "payment-supplier",
            kit::choices(names),
            selected,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.supplier = ids[i];
                    this.saved = None;
                    this.failed = None;
                    cx.notify();
                })
            },
        );
        let typed = |label: &str, error: &Option<String>, field: &Entity<Field>| {
            kit::setting(t(label))
                .err(error.as_deref().map(t))
                .end(div().w(px(160.)).child(field.clone()))
        };
        let f = &self.fields;
        let form = kit::stack(vec![
            kit::setting(t("ספק"))
                .err(errors.supplier.as_deref().map(t))
                .end(supplier),
            typed("תאריך התשלום", &errors.date, &f.date),
            typed("סכום ₪", &errors.amount, &f.amount),
            typed("בנק", &errors.bank, &f.bank),
            typed("סניף", &errors.branch, &f.branch),
            typed("מספר צ'ק", &errors.number, &f.number),
            typed("תאריך פרעון (ריק: ביום התשלום)", &errors.due, &f.due),
        ]);
        let failed = self
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t("התשלום לא נקלט"), Some(t(e))));
        let saved = self
            .saved
            .as_ref()
            .map(|text| kit::banner(Tone::Ok, t(text), None));
        let leaving = self.leaving.then(|| {
            let what = t("לחיצה נוספת על Esc תמחק את מה שהוקלד");
            kit::banner(Tone::Warn, t("התשלום עוד לא נקלט"), Some(what))
        });
        kit::groups()
            .track_focus(&self.area)
            .children(saved)
            .children(failed)
            .children(leaving)
            .child(form)
            .children(self.supplier.map(|supplier| self.open_list(supplier, cx)))
            .child(kit::note(t(KEYS)))
    }

    /// What the payment would close.
    fn open_list(&self, supplier: i64, cx: &gpui::App) -> Div {
        let as_of = match parse_day(self.fields.date.read(cx).text()) {
            Ok(Some(date)) => date,
            _ => return div(),
        };
        let found = self.open().and_then(|book| {
            book.open_invoices(supplier, as_of)
                .map_err(|e| e.to_string())
        });
        match found {
            Err(e) => kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את החשבוניות הפתוחות"),
                Some(t(&e)),
            ),
            Ok(invoices) if invoices.is_empty() => {
                kit::empty_state(Icon::Tag, t("לספק אין חשבוניות פתוחות בתאריך התשלום"), None)
            }
            Ok(invoices) => div()
                .flex()
                .flex_col()
                .gap(px(crate::theme::S_4))
                .child(grid(&invoices))
                .child(kit::note(t(
                    "התשלום סוגר את החשבוניות לפי מועד הפירעון, מהמוקדם למאוחר",
                ))),
        }
    }
}

fn grid(invoices: &[OpenInvoice]) -> Div {
    let headers = ["מספר", "אצל הספק", "פירעון", "סה\"כ", "יתרה לתשלום"]
        .map(t)
        .to_vec();
    let cell = |text: String| div().child(t(&text)).into_any_element();
    let rows = invoices
        .iter()
        .map(|i| {
            vec![
                cell(ltr(i.number.to_string())),
                cell(ltr(&i.supplier_number)),
                kit::date(i.due).into_any_element(),
                kit::money(i.total).into_any_element(),
                kit::money(i.open).into_any_element(),
            ]
        })
        .collect();
    kit::table(headers, &WIDTHS, &[2, 3, 4], rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_due_date_is_the_payment_date() {
        let draft = Draft {
            supplier: Some(1),
            date: "28/12/2026".to_owned(),
            amount: "100".to_owned(),
            bank: "12".to_owned(),
            branch: "600".to_owned(),
            number: "501".to_owned(),
            due: String::new(),
        };
        let payment = draft.check().ok().unwrap();
        assert_eq!((payment.amount, payment.due), (10_000, payment.date));
        let errors = Draft {
            bank: "0".to_owned(),
            ..draft
        }
        .check()
        .unwrap_err();
        assert!(errors.bank.is_some() && errors.branch.is_none());
    }
}
