//! The new invoice form: customer, date, type and lines, with live totals. Saving issues the
//! document, which gives it the next number of its type and records it in the journal.

use std::path::PathBuf;

use auden_core::customer::CardKind;
use auden_core::document::{
    DocumentContent, DocumentError, DocumentKind, DocumentLine, DocumentTotals, parse_quantity,
};
use auden_core::item::Item;
use auden_core::money::{format_agorot, parse_agorot};
use auden_store::{BookDb, BusinessDb, Document, StoreError};
use chrono::NaiveDate;
use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, SharedString, Stateful, div, prelude::*, px,
};

use crate::documents::{day, ils, parse_day};
use crate::field::Field;
use crate::kit::{self, Variant, ltr, t};
use crate::theme as th;

const KINDS: [DocumentKind; 2] = [DocumentKind::TaxInvoice, DocumentKind::InvoiceReceipt];
/// How many customers or items are offered under a search box.
const OFFERED: usize = 5;

/// One line as typed.
#[derive(Clone, Default)]
struct LineText {
    description: String,
    quantity: String,
    price: String,
    /// The picked item card and its name.
    item: Option<(u32, String)>,
}

impl LineText {
    fn parse(&self) -> Result<DocumentLine, String> {
        let description = self.description.trim();
        if description.is_empty() {
            return Err(DocumentError::EmptyDescription.to_string());
        }
        let quantity = parse_quantity(&self.quantity).map_err(|e| e.to_string())?;
        let unit_price = parse_agorot(&self.price).map_err(|e| e.to_string())?;
        // A description that was rewritten is free text, no longer that item.
        let item = self.item.as_ref().filter(|(_, name)| name == description);
        Ok(DocumentLine {
            project: None,
            item: item.map(|&(number, _)| number),
            description: description.to_owned(),
            quantity,
            unit_price,
            sort_code: None,
        })
    }
}

#[derive(Default)]
struct Errors {
    date: Option<String>,
    customer: Option<String>,
    /// The document as a whole.
    document: Option<String>,
    /// One entry for every line.
    lines: Vec<Option<String>>,
}

struct Draft {
    kind: DocumentKind,
    date: String,
    customer: Option<i64>,
    lines: Vec<LineText>,
}

impl Draft {
    fn check(&self) -> Result<DocumentContent, Errors> {
        let mut errors = Errors::default();
        let date = match parse_day(&self.date) {
            Ok(Some(date)) => Some(date),
            Ok(None) => {
                errors.date = Some("תאריך המסמך הוא שדה חובה".to_owned());
                None
            }
            Err(e) => {
                errors.date = Some(e);
                None
            }
        };
        if self.customer.is_none() {
            errors.customer = Some(DocumentError::NoCustomer.to_string());
        }
        if self.lines.is_empty() {
            errors.document = Some(DocumentError::NoLines.to_string());
        }
        let mut lines = Vec::new();
        for line in &self.lines {
            match line.parse() {
                Ok(line) => {
                    lines.push(line);
                    errors.lines.push(None);
                }
                Err(e) => errors.lines.push(Some(e)),
            }
        }
        match (date, self.customer) {
            (Some(date), Some(customer))
                if !lines.is_empty() && lines.len() == self.lines.len() =>
            {
                Ok(DocumentContent {
                    kind: self.kind,
                    date,
                    due: None,
                    customer,
                    notes: String::new(),
                    lines,
                })
            }
            _ => Err(errors),
        }
    }

    /// The totals of the lines that can already be read. `None` when they are too large.
    fn totals(&self, vat_rate: u32) -> Option<DocumentTotals> {
        let content = DocumentContent {
            kind: self.kind,
            date: NaiveDate::default(),
            due: None,
            customer: 0,
            notes: String::new(),
            lines: self.lines.iter().filter_map(|l| l.parse().ok()).collect(),
        };
        content.totals(vat_rate).ok()
    }
}

/// What the form needs from the book.
struct Choices {
    /// Cards a document may be issued to, ordered by name.
    customers: Vec<(i64, String)>,
    items: Vec<Item>,
    vat_rate: u32,
    /// The next number of each of `KINDS`.
    numbers: [u32; 2],
}

fn read_choices(book: &BookDb) -> Result<Choices, StoreError> {
    let customers = book
        .list_customers()?
        .into_iter()
        .filter(|c| c.customer.active && c.customer.kind != CardKind::Supplier)
        .map(|c| (c.id, c.customer.name))
        .collect();
    let mut items = book.search_items("")?;
    items.retain(|item| item.active);
    Ok(Choices {
        customers,
        items,
        vat_rate: book.vat_rate()?,
        numbers: [book.next_number(KINDS[0])?, book.next_number(KINDS[1])?],
    })
}

struct LineFields {
    /// Keeps element ids stable when a line above is removed.
    id: u64,
    description: Entity<Field>,
    quantity: Entity<Field>,
    price: Entity<Field>,
    item: Option<(u32, String)>,
}

impl LineFields {
    fn text(&self, cx: &gpui::App) -> LineText {
        LineText {
            description: self.description.read(cx).text().to_owned(),
            quantity: self.quantity.read(cx).text().to_owned(),
            price: self.price.read(cx).text().to_owned(),
            item: self.item.clone(),
        }
    }
}

pub enum Event {
    /// The id of the document that was issued.
    Issued(i64),
    Cancelled,
}

pub struct NewDocument {
    db: PathBuf,
    book: String,
    choices: Result<Choices, String>,
    /// An index into `KINDS`.
    kind: usize,
    date: Entity<Field>,
    search: Entity<Field>,
    customer: Option<i64>,
    lines: Vec<LineFields>,
    next_line: u64,
    /// A save was attempted, so every error is shown.
    tried: bool,
    failed: Option<String>,
}

impl EventEmitter<Event> for NewDocument {}

fn new_field(latin: bool, cx: &mut Context<NewDocument>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    // Typing changes the totals and the offered names.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

fn open(db: &PathBuf, book: &str) -> Result<BookDb, StoreError> {
    BusinessDb::open(db)?.open_book(&book.parse()?)
}

fn issue(book: &BookDb, content: &DocumentContent) -> Result<Document, StoreError> {
    book.add_issued(content)
}

impl NewDocument {
    pub fn new(db: PathBuf, book: String, cx: &mut Context<Self>) -> Self {
        let choices = open(&db, &book)
            .and_then(|book| read_choices(&book))
            .map_err(|e| e.to_string());
        let date = new_field(true, cx);
        let today = day(chrono::Local::now().date_naive());
        date.update(cx, |f, cx| f.set(&today, cx));
        let mut this = NewDocument {
            db,
            book,
            choices,
            kind: 0,
            date,
            search: new_field(false, cx),
            customer: None,
            lines: Vec::new(),
            next_line: 0,
            tried: false,
            failed: None,
        };
        this.add_line(cx);
        this
    }

    fn add_line(&mut self, cx: &mut Context<Self>) {
        let line = LineFields {
            id: self.next_line,
            description: new_field(false, cx),
            quantity: new_field(true, cx),
            price: new_field(true, cx),
            item: None,
        };
        line.quantity.update(cx, |f, cx| f.set("1", cx));
        self.next_line += 1;
        self.lines.push(line);
        cx.notify();
    }

    /// Puts an item card on a line with its name and price.
    fn pick(&mut self, index: usize, number: u32, cx: &mut Context<Self>) {
        let Ok(choices) = &self.choices else { return };
        let Some(item) = choices.items.iter().find(|i| i.number == number) else {
            return;
        };
        let name = item.name.trim().to_owned();
        let price = format_agorot(item.price);
        let Some(line) = self.lines.get_mut(index) else {
            return;
        };
        line.description.update(cx, |f, cx| f.set(&name, cx));
        line.price.update(cx, |f, cx| f.set(&price, cx));
        line.item = Some((number, name));
        cx.notify();
    }

    fn draft(&self, cx: &gpui::App) -> Draft {
        Draft {
            kind: KINDS[self.kind],
            date: self.date.read(cx).text().to_owned(),
            customer: self.customer,
            lines: self.lines.iter().map(|l| l.text(cx)).collect(),
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.tried = true;
        self.failed = None;
        if let Ok(content) = self.draft(cx).check() {
            match open(&self.db, &self.book).and_then(|book| issue(&book, &content)) {
                Ok(document) => cx.emit(Event::Issued(document.id)),
                Err(e) => self.failed = Some(e.to_string()),
            }
        }
        cx.notify();
    }

    /// `AUDEN_DIALOG=new-filled|new-issued`: a picked customer, an item and a free line.
    /// Picks the document kind, an index into `KINDS`.
    pub fn set_kind(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.kind = kind.min(KINDS.len() - 1);
        cx.notify();
    }

    pub fn fill_sample(&mut self, cx: &mut Context<Self>) {
        let Ok(choices) = &self.choices else { return };
        self.customer = choices.customers.first().map(|c| c.0);
        let item = choices.items.first().map(|i| i.number);
        if let Some(number) = item {
            self.pick(0, number, cx);
            self.lines[0].quantity.update(cx, |f, cx| f.set("4", cx));
        }
        self.add_line(cx);
        if let Some(line) = self.lines.last() {
            line.description
                .update(cx, |f, cx| f.set("הובלה והרכבה", cx));
            line.price.update(cx, |f, cx| f.set("350.50", cx));
        }
    }

    /// Cancel and the page's one accent button.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let cancel = kit::button("document-cancel", t("ביטול"), Variant::Standard).on_click(
            cx.listener(|_, _, _, cx| {
                kit::close_menu();
                cx.emit(Event::Cancelled);
            }),
        );
        let save = kit::button("document-issue", t("שמירה והפקה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(cancel)
            .child(save)
            .into_any_element()
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let choices = match &self.choices {
            Ok(choices) => choices,
            Err(error) => {
                return kit::banner(
                    kit::Tone::Bad,
                    t("לא הצלחנו לקרוא את ספר העסק"),
                    Some(t(error)),
                );
            }
        };
        let draft = self.draft(cx);
        let mut errors = draft.check().err().unwrap_or_default();
        if !self.tried {
            // Before the first save only what was typed and is already wrong.
            errors.customer = None;
            errors.document = None;
            for (error, line) in errors.lines.iter_mut().zip(&draft.lines) {
                let bad_quantity =
                    !line.quantity.is_empty() && parse_quantity(&line.quantity).is_err();
                let bad_price = !line.price.is_empty() && parse_agorot(&line.price).is_err();
                if !bad_quantity && !bad_price {
                    *error = None;
                } else if line.description.trim().is_empty() {
                    let probe = LineText {
                        description: "-".to_owned(),
                        quantity: if bad_quantity {
                            line.quantity.clone()
                        } else {
                            "1".into()
                        },
                        price: if bad_price {
                            line.price.clone()
                        } else {
                            "0".into()
                        },
                        item: None,
                    };
                    *error = probe.parse().err();
                }
            }
        }
        let failed = self
            .failed
            .as_ref()
            .map(|e| kit::banner(kit::Tone::Bad, t("המסמך לא הופק"), Some(t(e))));
        kit::groups()
            .children(failed)
            .child(self.header(choices, &errors, cx))
            .child(self.lines_card(choices, &draft, &errors, cx))
            .child(totals_card(
                choices.vat_rate,
                draft.totals(choices.vat_rate),
            ))
    }

    fn header(&self, choices: &Choices, errors: &Errors, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let kind = kit::combo(
            "new-kind",
            kit::choices(KINDS.map(|k| t(k.label()))),
            self.kind,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.kind = i;
                    cx.notify();
                })
            },
        );
        let number = ltr(choices.numbers[self.kind].to_string());
        let mut rows = vec![
            kit::setting(t("סוג מסמך"))
                .sub(t(&format!("המספר שיוקצה: {number}")))
                .end(kind),
            kit::setting(t("תאריך"))
                .sub(t("יום/חודש/שנה"))
                .err(errors.date.as_deref().map(t))
                .end(div().w(px(160.)).child(self.date.clone())),
        ];
        let picked = self
            .customer
            .and_then(|id| choices.customers.iter().find(|c| c.0 == id));
        let customer = kit::setting(t("לקוח")).err(errors.customer.as_deref().map(t));
        if let Some((_, name)) = picked {
            let change = kit::button("new-customer-change", t("החלפה"), Variant::Subtle).on_click(
                cx.listener(|this, _, _, cx| {
                    this.customer = None;
                    cx.notify();
                }),
            );
            let end = kit::row()
                .items_center()
                .gap(px(th::S_12))
                .child(kit::strong(t(name)))
                .child(change);
            rows.push(customer.end(end));
        } else {
            rows.push(
                customer
                    .sub(t("הקלדה מסננת לפי שם"))
                    .end(div().w(px(260.)).child(self.search.clone())),
            );
            let search = self.search.read(cx).text().trim().to_lowercase();
            let found: Vec<Stateful<Div>> = choices
                .customers
                .iter()
                .filter(|c| c.1.to_lowercase().contains(&search))
                .take(OFFERED)
                .map(|(id, name)| {
                    let id = *id;
                    offer(("new-customer", id as u64), t(name)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.customer = Some(id);
                            cx.notify();
                        },
                    ))
                })
                .collect();
            let none = found.is_empty().then(|| {
                kit::small(t(if choices.customers.is_empty() {
                    "אין לקוחות בספר, מוסיפים כרטיס במסך הלקוחות"
                } else {
                    "לא נמצא לקוח בשם הזה"
                }))
            });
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

    fn lines_card(
        &self,
        choices: &Choices,
        draft: &Draft,
        errors: &Errors,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = line_row(
            kit::small(t("פריט או תיאור חופשי")),
            kit::small(t("כמות")),
            kit::figure(kit::small(t("מחיר ליחידה ₪"))),
            kit::figure(kit::small(t("סה\"כ שורה"))),
            div(),
        );
        let mut card = kit::card().gap(px(th::S_8)).child(header);
        for (index, (line, text)) in self.lines.iter().zip(&draft.lines).enumerate() {
            let id = line.id;
            let total = text
                .parse()
                .ok()
                .and_then(|l| l.total().ok())
                .map(|total| ltr(ils(total)))
                .unwrap_or_default();
            let remove = kit::button(("new-line-remove", id), t("הסרה"), Variant::SubtleDanger)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.lines.retain(|l| l.id != id);
                    cx.notify();
                }));
            let row = line_row(
                line.description.clone(),
                line.quantity.clone(),
                line.price.clone(),
                div().child(total),
                remove,
            );
            // Item cards whose name or number holds what was typed, until one is picked.
            let typed = text.description.trim().to_lowercase();
            let linked = text
                .item
                .as_ref()
                .is_some_and(|(_, n)| n.to_lowercase() == typed);
            let offers: Vec<Stateful<Div>> = choices
                .items
                .iter()
                .filter(|_| !typed.is_empty() && !linked)
                .filter(|i| i.name.to_lowercase().contains(&typed) || i.number.to_string() == typed)
                .take(OFFERED)
                .map(|item| {
                    let number = item.number;
                    let label = format!("{} · {}", item.name, ltr(ils(item.price)));
                    offer(
                        SharedString::from(format!("new-item-{id}-{number}")),
                        t(&label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(index, number, cx)))
                })
                .collect();
            let error = errors
                .lines
                .get(index)
                .and_then(Option::as_deref)
                .map(|e| kit::small(t(e)).text_color(th::danger()));
            card = card.child(
                kit::col()
                    .gap(px(th::S_4))
                    .child(row)
                    .children(offers)
                    .children(error),
            );
        }
        let add = kit::button("new-line-add", t("הוספת שורה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.add_line(cx)));
        let none = errors
            .document
            .as_deref()
            .map(|e| kit::fill(kit::small(t(e))).text_color(th::danger()));
        card.children(none).child(kit::row().child(add))
    }
}

/// One offered name under a search box.
pub(crate) fn offer(id: impl Into<gpui::ElementId>, label: SharedString) -> Stateful<Div> {
    kit::tabbable(kit::ring_border(kit::row().id(id)))
        .h(px(th::CTL_H))
        .px(px(th::S_8))
        .items_center()
        .rounded(px(th::R_CTL))
        .cursor_pointer()
        .hover(kit::hover_item)
        .active(kit::press_item)
        .child(label)
}

/// The columns shared by the lines and their headings.
fn line_row(
    description: impl IntoElement,
    quantity: impl IntoElement,
    price: impl IntoElement,
    total: impl IntoElement,
    end: impl IntoElement,
) -> Div {
    kit::columns()
        .child(div().flex_1().min_w(px(0.)).child(description))
        .child(div().w(px(72.)).flex_none().child(quantity))
        .child(div().w(px(112.)).flex_none().child(price))
        .child(div().w(px(104.)).flex_none().child(kit::figure(total)))
        .child(kit::row().w(px(64.)).flex_none().child(end))
}

fn totals_card(vat_rate: u32, totals: Option<DocumentTotals>) -> Div {
    let amount = |agorot: fn(DocumentTotals) -> i64| {
        totals.map_or_else(
            || DocumentError::Overflow.to_string(),
            |v| ltr(ils(agorot(v))),
        )
    };
    let value = |label: &str, text: String| {
        kit::setting(t(label)).end(kit::para(t(&text)).text_color(th::ink()))
    };
    // Basis points as a percentage.
    let rate = format_agorot(vat_rate.into());
    let rate = rate.trim_end_matches('0').trim_end_matches('.');
    kit::stack(vec![
        value("סכום לפני מע\"מ", amount(|v| v.subtotal)),
        value(
            &format!("מע\"מ {}", ltr(format!("{rate}%"))),
            amount(|v| v.vat),
        ),
        kit::setting(t("סה\"כ לתשלום")).end(kit::strong(t(&amount(|v| v.total)))),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use auden_core::journal::JournalEntry;

    fn line(description: &str, quantity: &str, price: &str) -> LineText {
        LineText {
            description: description.to_owned(),
            quantity: quantity.to_owned(),
            price: price.to_owned(),
            item: None,
        }
    }

    fn draft(customer: Option<i64>, lines: Vec<LineText>) -> Draft {
        Draft {
            kind: DocumentKind::TaxInvoice,
            date: "28/12/2026".to_owned(),
            customer,
            lines,
        }
    }

    #[test]
    fn what_is_wrong_is_said_where_it_is() {
        let errors = draft(None, Vec::new()).check().unwrap_err();
        assert_eq!(errors.customer.unwrap(), "יש לבחור לקוח");
        assert_eq!(errors.document.unwrap(), DocumentError::NoLines.to_string());
        let errors = draft(Some(1), vec![line("א", "0", "5"), line("ב", "1", "abc")])
            .check()
            .unwrap_err();
        assert!(
            errors.lines[0]
                .as_ref()
                .unwrap()
                .starts_with("כמות לא תקינה")
        );
        assert!(
            errors.lines[1]
                .as_ref()
                .unwrap()
                .starts_with("סכום לא תקין")
        );
    }

    #[test]
    fn an_issued_form_gets_the_next_number_and_a_balanced_entry() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let book = open(&source.db, &source.book.unwrap()).unwrap();
        let choices = read_choices(&book).unwrap();
        let typed = draft(
            Some(choices.customers[0].0),
            vec![line("ייעוץ", "2.5", "100.10")],
        );
        assert_eq!(typed.totals(choices.vat_rate).unwrap().subtotal, 25_025);

        let content = typed.check().ok().unwrap();
        let issued = issue(&book, &content).unwrap();
        assert_eq!(issued.number, Some(choices.numbers[0]));
        assert_eq!(issued.content.lines[0].unit_price, 10_010);
        assert_eq!(
            book.next_number(DocumentKind::TaxInvoice).unwrap(),
            choices.numbers[0] + 1
        );
        let listed = book
            .list_documents(DocumentKind::TaxInvoice, today, today)
            .unwrap();
        assert_eq!(listed, [issued.clone()]);
        let entries = book.list_entries(today, today).unwrap();
        let posted: Vec<&JournalEntry> = entries
            .iter()
            .filter(|e| Some(e.number) == issued.number)
            .filter(|e| e.reference == DocumentKind::TaxInvoice.label())
            .collect();
        assert_eq!(posted.len(), 1);
        posted[0].validate().unwrap();
    }
}
