//! The issued documents of the open book: filter the list by type and dates, look at one with its
//! lines and totals, or write a new invoice.

use std::collections::HashMap;
use std::path::PathBuf;

use auden_core::credit_note;
use auden_core::document::{DocumentKind, format_quantity};
use auden_core::money::format_agorot;
pub(crate) use auden_core::money::format_ils as ils;
use auden_core::print::Mark;
use auden_core::tax_allocation::{AllocationStatus, ConfirmationNumber};
use auden_store::{AllocationEntry, BookDb, BusinessDb, Document, PrintSource, StoreError};
use chrono::NaiveDate;
use gpui::{AnyElement, ClipboardItem, Context, Div, Entity, div, prelude::*, px};

use crate::doc_new::{self, NewDocument};
use crate::field::Field;
use crate::kit::Progress;
use crate::kit::{self, Icon, MenuItem, Tone, Variant, ltr, t};
use crate::print_action;
use crate::theme as th;

pub(crate) fn day(date: NaiveDate) -> String {
    date.format("%d/%m/%Y").to_string()
}

/// A typed end of the date range. Empty means that side is open.
pub(crate) fn parse_day(text: &str) -> Result<Option<NaiveDate>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(text, "%d/%m/%Y")
        .map(Some)
        .map_err(|_| "תאריך בצורה יום/חודש/שנה".to_owned())
}

/// Issued documents of the wanted types within the range, newest first.
pub(crate) fn find(
    book: &BookDb,
    kind: Option<DocumentKind>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<Vec<Document>, StoreError> {
    // The store compares ISO text, so the open ends stay within four digit years.
    let from = from
        .or(NaiveDate::from_ymd_opt(0, 1, 1))
        .unwrap_or_default();
    let to = to
        .or(NaiveDate::from_ymd_opt(9999, 12, 31))
        .unwrap_or_default();
    let kinds = match &kind {
        Some(kind) => std::slice::from_ref(kind),
        None => &DocumentKind::ALL,
    };
    let mut found = Vec::new();
    for &kind in kinds {
        found.extend(book.list_documents(kind, from, to)?);
    }
    found.sort_by_key(|d| std::cmp::Reverse((d.content.date, d.id)));
    Ok(found)
}

/// Whether the customer of this document still waits for its allocation number: one is needed,
/// or may be, and none arrived. A refusal is a decision to take, not a wait.
pub(crate) fn waits_for_number(document: &Document, allocation: Option<&AllocationEntry>) -> bool {
    use AllocationStatus::{Error, NeedsDetails, Pending, Unknown};

    !document.is_cancelled()
        && allocation.is_some_and(|entry| {
            matches!(
                entry.allocation.status,
                NeedsDetails | Pending | Unknown | Error
            )
        })
}

/// Every issued document and the customers' names, as read from the book.
struct Loaded {
    documents: Vec<Document>,
    customers: HashMap<i64, String>,
    /// By document id.
    allocations: HashMap<i64, AllocationEntry>,
}

impl Loaded {
    fn customer(&self, id: i64) -> &str {
        self.customers.get(&id).map_or("", String::as_str)
    }
}

pub struct Documents {
    db: PathBuf,
    book: Option<String>,
    loaded: Result<Loaded, String>,
    /// 0 is every type, then `DocumentKind::ALL` in order.
    kind: usize,
    /// Only the documents waiting for an allocation number.
    pending: bool,
    from: Entity<Field>,
    to: Entity<Field>,
    /// The document being looked at; `None` shows the list.
    shown: Option<i64>,
    rows: kit::RowNav,
    /// The outcome of saving the shown document for printing.
    printed: Option<Progress>,
    /// The allocation number being typed for the shown document.
    allocation: Entity<Field>,
    /// Why the typed number was not saved.
    refused: Option<String>,
    /// The invoice being written.
    form: Option<Entity<NewDocument>>,
}

fn new_field(cx: &mut Context<Documents>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(true, cx));
    // Typing changes the list.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Documents {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut this = Documents {
            db,
            book,
            loaded: Err(String::new()),
            kind: 0,
            pending: false,
            from: new_field(cx),
            to: new_field(cx),
            shown: None,
            rows: Default::default(),
            printed: None,
            allocation: new_field(cx),
            refused: None,
            form: None,
        };
        this.reload();
        this
    }

    fn read(&self) -> Result<Loaded, StoreError> {
        let mut loaded = Loaded {
            documents: Vec::new(),
            customers: HashMap::new(),
            allocations: HashMap::new(),
        };
        let Some(number) = self.book.as_deref() else {
            return Ok(loaded);
        };
        let book = BusinessDb::open(&self.db)?.open_book(&number.parse()?)?;
        loaded.documents = find(&book, None, None, None)?;
        loaded.customers = book
            .list_customers()?
            .into_iter()
            .map(|card| (card.id, card.customer.name))
            .collect();
        loaded.allocations = book
            .allocations()?
            .into_iter()
            .map(|entry| (entry.allocation.document, entry))
            .collect();
        Ok(loaded)
    }

    fn reload(&mut self) {
        self.loaded = self.read().map_err(|e| e.to_string());
    }

    /// Back to the list, read again.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.printed = None;
        self.form = None;
        self.clear_entry(cx);
        self.reload();
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.reset_filters(cx);
        self.visit(cx);
    }

    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.kind = 0;
        self.pending = false;
        for field in [&self.from, &self.to] {
            field.update(cx, |f, cx| f.set("", cx));
        }
        cx.notify();
    }

    /// The list of the documents waiting for an allocation number, whatever their type and date.
    pub fn show_pending(&mut self, cx: &mut Context<Self>) {
        self.reset_filters(cx);
        self.pending = true;
    }

    pub fn show(&mut self, id: i64, cx: &mut Context<Self>) {
        self.shown = Some(id);
        self.clear_entry(cx);
        cx.notify();
    }

    /// `AUDEN_DIALOG=detail`: the newest tax invoice, for screenshots.
    pub fn show_first(&mut self, cx: &mut Context<Self>) {
        self.shown = self.loaded.as_ref().ok().and_then(|loaded| {
            let mut documents = loaded.documents.iter();
            documents
                .find(|d| d.content.kind == DocumentKind::TaxInvoice)
                .map(|d| d.id)
        });
        cx.notify();
    }

    /// Opens an empty invoice form.
    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        let Some(book) = self.book.clone() else {
            return;
        };
        kit::close_menu();
        let db = self.db.clone();
        let form = cx.new(|cx| NewDocument::new(db, book, cx));
        cx.observe(&form, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&form, |this, _, event, cx| {
            this.visit(cx);
            if let doc_new::Event::Issued(id) = event {
                this.shown = Some(*id);
            }
        })
        .detach();
        self.form = Some(form);
        cx.notify();
    }

    /// Opens an empty form on the document kind at `kind` in the form's list.
    pub fn start_new_of(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.start_new(cx);
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| form.set_kind(kind, cx));
        }
    }

    /// `AUDEN_DIALOG=new-filled|new-issued`: the form with sample values, for screenshots.
    pub fn fill_new(&mut self, issue: bool, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| {
                form.fill_sample(cx);
                if issue {
                    form.save(cx);
                }
            });
        }
    }

    /// The list and a document keep their own scroll positions.
    pub fn scroll_id(&self) -> &'static str {
        if self.form.is_some() {
            return "document-new";
        }
        match self.shown {
            Some(_) => "document",
            None => "documents",
        }
    }

    pub fn take_land(&mut self, cx: &mut Context<Self>) -> Option<gpui::FocusHandle> {
        let form = self.form.as_ref()?;
        form.update(cx, |form, _| form.take_land())
    }

    /// The keys of the form that act before the focused control sees them.
    pub fn screen_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| form.screen_key(event, window, cx));
        }
    }

    pub fn escape(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if let Some(form) = &self.form
            && doc_new::is_escape(event)
        {
            form.update(cx, |form, cx| form.cancel(cx));
            cx.stop_propagation();
        }
    }

    /// The customer of the listed document whose lines come to this much before VAT.
    #[cfg(test)]
    pub fn listed(&self, subtotal: i64) -> Option<String> {
        let loaded = self.loaded.as_ref().ok()?;
        let found = loaded.documents.iter().find(|d| {
            let lines = &d.content.lines;
            lines.iter().filter_map(|l| l.total().ok()).sum::<i64>() == subtotal
        })?;
        loaded.customers.get(&found.content.customer).cloned()
    }

    /// The buttons beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(form) = &self.form {
            return Some(form.update(cx, |form, cx| form.actions(cx)));
        }
        self.book.as_ref()?;
        if self.shown.is_none() {
            // With nothing issued the empty state holds the screen's one action.
            if self.loaded.as_ref().is_ok_and(|l| l.documents.is_empty()) {
                return None;
            }
            let new = kit::button("documents-new", t("חשבונית חדשה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
            return Some(new.into_any_element());
        }
        let back = kit::button("documents-back", t("חזרה לרשימה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.visit(cx)));
        Some(back.into_any_element())
    }

    /// The row in focus and whether a record is open, for the keystroke tests.
    #[cfg(test)]
    pub fn row_focus(&self, window: &gpui::Window) -> (Option<i64>, bool) {
        (self.rows.focused(window), self.shown.is_some())
    }

    /// The page body.
    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return kit::no_business(Icon::Page, "המסמכים יופיעו אחרי בחירת עסק");
        }
        if let Some(form) = &self.form {
            return form.update(cx, |form, cx| form.body(cx));
        }
        let loaded = match &self.loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                return kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את המסמכים"), Some(t(error)));
            }
        };
        let shown = self
            .shown
            .and_then(|id| loaded.documents.iter().find(|d| d.id == id));
        match shown {
            Some(document) => {
                let customer = loaded.customer(document.content.customer);
                let allocation = loaded.allocations.get(&document.id);
                let card = self.allocation_card(document, allocation, cx);
                detail(document, customer, card).child(self.print_card(document, cx))
            }
            None if loaded.documents.is_empty() => kit::empty_state(
                Icon::Page,
                t("עדיין לא הופקו מסמכים"),
                Some(
                    kit::button("documents-first", t("הפקת המסמך הראשון"), Variant::Primary)
                        .on_click(cx.listener(|this, _, _, cx| this.start_new(cx))),
                ),
            ),
            None => self.list(loaded, cx),
        }
    }

    fn clear_entry(&mut self, cx: &mut Context<Self>) {
        self.refused = None;
        self.allocation.update(cx, |f, cx| f.set("", cx));
    }

    fn save_number(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(book) = &self.book else {
            return;
        };
        let typed = self.allocation.read(cx).text().to_owned();
        let saved = ConfirmationNumber::parse(&typed)
            .map_err(|error| error.to_string())
            .and_then(|number| {
                book.parse()
                    .map_err(StoreError::from)
                    .and_then(|book| BusinessDb::open(&self.db)?.open_book(&book))
                    .and_then(|book| book.set_allocation_number(id, &number))
                    .map_err(|error| error.to_string())
            });
        match saved {
            Ok(()) => {
                self.clear_entry(cx);
                self.printed = None;
                self.reload();
            }
            Err(error) => self.refused = Some(error),
        }
        cx.notify();
    }

    /// The allocation state of a tax invoice, with the box for a number received by hand.
    /// `None` for other documents.
    fn allocation_card(
        &self,
        document: &Document,
        entry: Option<&AllocationEntry>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !matches!(
            document.content.kind,
            DocumentKind::TaxInvoice | DocumentKind::InvoiceReceipt
        ) {
            return None;
        }
        let state = match entry {
            Some(entry) => state_tag(entry.allocation.status),
            None => kit::status(t("לא נבדק"), Tone::Neutral),
        };
        let mut rows = vec![kit::setting(t("מספר הקצאה")).end(div().child(state))];
        let number = entry.and_then(|e| e.allocation.confirmation_number.as_ref());
        if let Some(number) = number {
            let value =
                kit::para(gpui::SharedString::from(ltr(number.as_str()))).text_color(th::ink());
            rows.push(kit::setting(t("המספר שהתקבל")).end(value));
        }
        let locked = entry.is_some_and(|e| e.locked);
        if !locked && !document.is_cancelled() {
            let id = document.id;
            let label = if number.is_some() {
                "תיקון המספר"
            } else {
                "שמירת המספר"
            };
            let save = kit::button("allocation-save", t(label), Variant::Standard)
                .on_click(cx.listener(move |this, _, _, cx| this.save_number(id, cx)));
            let entry = kit::row()
                .items_center()
                .gap(px(th::S_8))
                .child(div().w(px(260.)).child(self.allocation.clone()))
                .child(save);
            rows.push(
                kit::setting(t("הזנה ידנית"))
                    .sub(t("9 עד 30 ספרות, כפי שהתקבלו מרשות המסים"))
                    .end(entry),
            );
        }
        let refused = self
            .refused
            .as_ref()
            .map(|error| kit::banner(Tone::Bad, t("המספר לא נשמר"), Some(t(error))));
        Some(kit::groups().children(refused).child(kit::stack(rows)))
    }

    /// Saving the document and its credit notes for printing, as the original or as a copy.
    fn print_card(&self, document: &Document, cx: &mut Context<Self>) -> Div {
        let Some(book) = &self.book else {
            return div();
        };
        let mut sources = vec![(
            document.content.kind.label().to_owned(),
            PrintSource::Document(document.id),
        )];
        let credits = BusinessDb::open(&self.db)
            .and_then(|db| db.open_book(&book.parse()?))
            .and_then(|book| book.credit_numbers(document.id));
        sources.extend(credits.unwrap_or_default().into_iter().map(|number| {
            let name = format!("{} {}", credit_note::LABEL, ltr(number.to_string()));
            (name, PrintSource::CreditNote(number))
        }));
        let rows = sources
            .into_iter()
            .enumerate()
            .map(|(index, (name, source))| {
                let mut button = |id, label, mark| {
                    let target = (self.db.clone(), book.clone(), source, mark);
                    let slot: print_action::Slot<Self> = |this| &mut this.printed;
                    let look = (label, Variant::Standard);
                    print_action::button((id, index as u64), look, target, slot, cx)
                };
                let buttons = kit::row()
                    .gap(px(th::S_8))
                    .child(button("print-copy", "שמירת העתק", Mark::Copy))
                    .child(button("print-original", "שמירת מקור", Mark::Original));
                kit::setting(t(&name))
                    .sub(t("קובצי HTML ו-PDF להדפסה"))
                    .end(buttons)
            });
        let card = kit::stack(rows.collect());
        kit::groups()
            .children(self.printed.as_ref().map(print_action::banner))
            .child(card)
    }

    fn filters(
        &self,
        from_error: Option<String>,
        to_error: Option<String>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut labels = vec![t("כל הסוגים")];
        labels.extend(DocumentKind::ALL.map(|k| t(k.label())));
        let view = cx.entity();
        let kind = kit::combo(
            "document-kind",
            kit::choices(labels),
            self.kind,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.kind = i;
                    cx.notify();
                })
            },
        );
        let view = cx.entity();
        let waiting = kit::combo(
            "document-allocation",
            kit::choices(vec![t("כל המסמכים"), t("ממתינים למספר")]),
            usize::from(self.pending),
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.pending = i == 1;
                    cx.notify();
                })
            },
        );
        let date = |label: &str, error: Option<String>, field: &Entity<Field>| {
            let error = error.map(|e| kit::small(t(&e)).text_color(th::danger()));
            kit::labelled(label, div().w(px(140.)).child(field.clone())).children(error)
        };
        let row = kit::filter_bar()
            .child(kit::labelled("סוג מסמך", div().child(kind)))
            .child(kit::labelled("הקצאה", div().child(waiting)))
            .child(date("מתאריך", from_error, &self.from))
            .child(date("עד תאריך", to_error, &self.to));
        kit::card()
            .child(row)
            .child(kit::fill(kit::small(t("תאריך בצורה יום/חודש/שנה, או ריק"))))
    }

    fn list(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let from = parse_day(self.from.read(cx).text());
        let to = parse_day(self.to.read(cx).text());
        let filters = self.filters(from.clone().err(), to.clone().err(), cx);
        // A date that is still being typed leaves that side of the range open.
        let (from, to) = (from.ok().flatten(), to.ok().flatten());
        let kind = self.kind.checked_sub(1).map(|i| DocumentKind::ALL[i]);
        let listed: Vec<&Document> = loaded
            .documents
            .iter()
            .filter(|d| kind.is_none_or(|k| d.content.kind == k))
            .filter(|d| !self.pending || waits_for_number(d, loaded.allocations.get(&d.id)))
            .filter(|d| from.is_none_or(|day| d.content.date >= day))
            .filter(|d| to.is_none_or(|day| d.content.date <= day))
            .collect();
        let ids: Vec<i64> = listed.iter().map(|d| d.id).collect();
        let nav = self.rows.rows(&ids, cx);
        let rows: Vec<_> = nav
            .into_iter()
            .zip(listed)
            .map(|(nav, d)| {
                let customer = loaded.customer(d.content.customer);
                let state = loaded.allocations.get(&d.id);
                let cells = self.row(d, customer, state, nav.is_current(), cx);
                (nav, cells)
            })
            .collect();
        let found = if rows.is_empty() {
            let clear = kit::clear_filter("documents-clear")
                .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx)));
            kit::no_results(t("אין מסמכים שמתאימים לסינון"), clear)
        } else {
            let headers = ["סוג", "מספר", "תאריך", "לקוח", "סה\"כ"].map(t);
            let mut headers = headers.to_vec();
            headers.push("".into());
            let view = cx.entity();
            let widths = [1.5, 0.7, 1.1, 2., 1.2, 1.4];
            kit::table_nav(headers, &widths, &[2, 4], rows, move |id, _, cx| {
                view.update(cx, |this, cx| this.open_row(id, cx))
            })
        };
        kit::groups().child(filters).child(found)
    }

    /// A row's "view".
    fn open_row(&mut self, id: i64, cx: &mut Context<Self>) {
        kit::close_menu();
        self.shown = Some(id);
        self.printed = None;
        self.clear_entry(cx);
        cx.notify();
    }

    fn row(
        &self,
        document: &Document,
        customer: &str,
        allocation: Option<&AllocationEntry>,
        current: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = document.id;
        let number = document.number.unwrap_or_default().to_string();
        let kind = kit::col().child(t(document.content.kind.label())).children(
            document
                .is_cancelled()
                .then(|| kit::status(t("מבוטל"), Tone::Neutral)),
        );
        let kind = kind.children(
            allocation
                .map(|entry| entry.allocation.status)
                .filter(|&status| status != AllocationStatus::NotRequired)
                .filter(|_| !document.is_cancelled())
                .map(state_tag),
        );
        let view = kit::button(("document-view", id as u64), t("צפייה"), Variant::Subtle)
            .tab_stop(current)
            .on_click(cx.listener(move |this, _, _, cx| this.open_row(id, cx)));
        let copy = number.clone();
        let more = kit::more_in_row(
            format!("document-more-{id}").into(),
            current,
            vec![MenuItem::new(t("העתקת מספר המסמך"))],
            move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())),
        );
        let actions = kit::row()
            .items_center()
            .gap(px(th::S_4))
            .child(view)
            .child(more);
        vec![
            kind.into_any_element(),
            div().child(ltr(&number)).into_any_element(),
            kit::date(document.content.date).into_any_element(),
            div().child(t(customer)).into_any_element(),
            kit::money(document.totals.total).into_any_element(),
            actions.into_any_element(),
        ]
    }
}

fn state_tag(status: AllocationStatus) -> Div {
    let tone = match status {
        AllocationStatus::Approved => Tone::Ok,
        AllocationStatus::NotRequired | AllocationStatus::DecisionSent => Tone::Neutral,
        AllocationStatus::Refused | AllocationStatus::Error => Tone::Bad,
        AllocationStatus::NeedsDetails
        | AllocationStatus::Pending
        | AllocationStatus::Unknown
        | AllocationStatus::DecisionPending => Tone::Warn,
    };
    kit::status(t(status.label()), tone)
}

/// One document: header, allocation state, lines and the totals block.
fn detail(document: &Document, customer: &str, allocation: Option<Div>) -> Div {
    let number = document.number.unwrap_or_default().to_string();
    let title = format!("{} {}", document.content.kind.label(), ltr(number));
    let state = document
        .is_cancelled()
        .then(|| kit::status(t("מבוטל"), Tone::Neutral));
    let value = |label: &str, value: gpui::SharedString| {
        kit::setting(t(label)).end(kit::para(value).text_color(th::ink()))
    };
    let mut header = vec![
        kit::setting(t(&title))
            .icon(Icon::Page)
            .end(div().children(state)),
        value("לקוח", t(customer)),
        value("תאריך", ltr(day(document.content.date)).into()),
    ];
    if let Some(due) = document.content.due {
        header.push(value("תאריך פירעון", ltr(day(due)).into()));
    }
    if !document.content.notes.is_empty() {
        header.push(value("הערות", t(&document.content.notes)));
    }

    let lines = document
        .content
        .lines
        .iter()
        .map(|line| {
            // The store validated the line when it was issued.
            let total = line.total().map(ils).unwrap_or_default();
            vec![
                div().child(t(&line.description)).into_any_element(),
                div()
                    .child(ltr(format_quantity(line.quantity)))
                    .into_any_element(),
                kit::money(line.unit_price).into_any_element(),
                div().child(ltr(total)).into_any_element(),
            ]
        })
        .collect();
    let lines = kit::table(
        ["פריט", "כמות", "מחיר ליחידה", "סה\"כ שורה"]
            .map(t)
            .to_vec(),
        &[2.6, 0.7, 1.2, 1.2],
        &[1, 2, 3],
        lines,
    );

    // Basis points as a percentage.
    let rate = format_agorot(document.vat_rate.into());
    let rate = rate.trim_end_matches('0').trim_end_matches('.');
    let totals = document.totals;
    let totals = kit::stack(vec![
        value("סכום לפני מע\"מ", ltr(ils(totals.subtotal)).into()),
        value(
            &format!("מע\"מ {}", ltr(format!("{rate}%"))),
            ltr(ils(totals.vat)).into(),
        ),
        kit::setting(t("סה\"כ לתשלום")).end(kit::strong(ltr(ils(totals.total)))),
    ]);

    kit::groups()
        .child(kit::stack(header))
        .children(allocation)
        .child(lines)
        .child(totals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_grouped_shekels() {
        assert_eq!(ils(0), "₪0.00");
        assert_eq!(ils(99_950), "₪999.50");
        assert_eq!(ils(123_456_789), "₪1,234,567.89");
        assert_eq!(ils(-100_000), "-₪1,000.00");
    }

    #[test]
    fn the_range_takes_typed_days_and_open_ends() {
        assert_eq!(parse_day(" "), Ok(None));
        assert_eq!(
            parse_day("05/03/2026"),
            Ok(NaiveDate::from_ymd_opt(2026, 3, 5))
        );
        assert!(parse_day("31/02/2026").is_err());
    }

    #[test]
    fn the_demo_book_lists_newest_first_and_filters() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let number = source.book.unwrap().parse().unwrap();
        let book = BusinessDb::open(&source.db)
            .unwrap()
            .open_book(&number)
            .unwrap();
        let all = find(&book, None, None, None).unwrap();
        assert_eq!(all.len(), 3);
        assert!(
            all.windows(2)
                .all(|w| w[0].content.date >= w[1].content.date)
        );
        let invoices = find(&book, Some(DocumentKind::TaxInvoice), None, None).unwrap();
        assert_eq!(invoices.len(), 1);
        assert!(invoices[0].content.lines.len() > 1);
        let recent = find(&book, None, Some(today - chrono::Days::new(20)), None).unwrap();
        assert_eq!(recent.len(), 2);
    }
}
