//! The customer and supplier cards of the open book: search the list, look at one card, add one.

use std::path::PathBuf;

use auden_core::customer::{CardKind, Customer, CustomerError};
use auden_store::{BookDb, BusinessDb, CustomerCard, StoreError};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div, prelude::*, px,
};

use crate::field::Field;
use crate::kit::{self, Icon, MenuItem, Tone, Variant, ltr, t};
use crate::theme as th;

const KINDS: [CardKind; 3] = [CardKind::Customer, CardKind::Supplier, CardKind::Both];

/// The choices of the dealer combo, in the order shown.
const DEALER: [(Option<bool>, &str); 3] =
    [(None, "לא ידוע"), (Some(true), "כן"), (Some(false), "לא")];

fn dealer_label(dealer: Option<bool>) -> &'static str {
    DEALER
        .into_iter()
        .find_map(|(value, label)| (value == dealer).then_some(label))
        .unwrap_or_default()
}

/// The add form's values as typed.
#[derive(Clone, PartialEq)]
struct Draft {
    name: String,
    kind: usize,
    tax_id: String,
    address: String,
    city: String,
    contact: String,
    phone: String,
    email: String,
    payment_days: String,
    withholding: String,
    active: bool,
    vat_dealer: usize,
}

impl Default for Draft {
    fn default() -> Self {
        Draft {
            name: String::new(),
            kind: 0,
            tax_id: String::new(),
            address: String::new(),
            city: String::new(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: String::new(),
            withholding: String::new(),
            active: true,
            vat_dealer: 0,
        }
    }
}

/// One message per row that can be refused.
#[derive(Default, Debug, PartialEq)]
struct Errors {
    name: Option<String>,
    tax_id: Option<String>,
    payment_days: Option<String>,
    withholding: Option<String>,
}

impl Draft {
    /// The command line's rules: empty optional values mean the same as leaving the flag out.
    fn check(&self) -> Result<Customer, Errors> {
        let mut errors = Errors::default();
        let name = self.name.trim();
        if name.is_empty() {
            errors.name = Some(CustomerError::EmptyName.to_string());
        }
        let tax_id = match self.tax_id.trim() {
            "" => None,
            value => value
                .parse()
                .map_err(|e: CustomerError| errors.tax_id = Some(e.to_string()))
                .ok(),
        };
        let payment_days = match self.payment_days.trim() {
            "" => 0,
            value => value.parse().unwrap_or_else(|_| {
                errors.payment_days = Some(format!("מספר ימים שלם, עד {}", u16::MAX));
                0
            }),
        };
        let withholding = match self.withholding.trim() {
            "" => Default::default(),
            value => value.parse().unwrap_or_else(|e: CustomerError| {
                errors.withholding = Some(e.to_string());
                Default::default()
            }),
        };
        if errors != Errors::default() {
            return Err(errors);
        }
        Ok(Customer {
            name: name.to_owned(),
            kind: KINDS[self.kind],
            tax_id,
            address: self.address.trim().to_owned(),
            city: self.city.trim().to_owned(),
            contact: self.contact.trim().to_owned(),
            phone: self.phone.trim().to_owned(),
            email: self.email.trim().to_owned(),
            payment_days,
            withholding,
            active: self.active,
            vat_dealer: DEALER[self.vat_dealer].0,
        })
    }

    /// What to show while typing: after a Save attempt everything, before it only what is already
    /// certainly wrong (a full length ID).
    fn shown_errors(&self, tried: bool) -> Errors {
        let errors = self.check().err().unwrap_or_default();
        if tried {
            return errors;
        }
        Errors {
            tax_id: errors
                .tax_id
                .filter(|_| self.tax_id.trim().chars().count() >= 9),
            ..Errors::default()
        }
    }
}

/// The search rule: part of the name, of the card number or of the ID.
fn matches(card: &CustomerCard, search: &str) -> bool {
    let search = search.trim().to_lowercase();
    card.customer.name.to_lowercase().contains(&search)
        || card.id.to_string().contains(&search)
        || card
            .customer
            .tax_id
            .as_ref()
            .is_some_and(|id| id.as_str().contains(&search))
}

struct Form {
    name: Entity<Field>,
    tax_id: Entity<Field>,
    address: Entity<Field>,
    city: Entity<Field>,
    contact: Entity<Field>,
    phone: Entity<Field>,
    email: Entity<Field>,
    payment_days: Entity<Field>,
    withholding: Entity<Field>,
    kind: usize,
    active: bool,
    vat_dealer: usize,
    tried: bool,
    failed: Option<String>,
    focus: FocusHandle,
}

impl Form {
    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |f: &Entity<Field>| f.read(cx).text().to_owned();
        Draft {
            name: text(&self.name),
            kind: self.kind,
            tax_id: text(&self.tax_id),
            address: text(&self.address),
            city: text(&self.city),
            contact: text(&self.contact),
            phone: text(&self.phone),
            email: text(&self.email),
            payment_days: text(&self.payment_days),
            withholding: text(&self.withholding),
            active: self.active,
            vat_dealer: self.vat_dealer,
        }
    }
}

pub struct Customers {
    db: PathBuf,
    book: Option<String>,
    cards: Result<Vec<CustomerCard>, String>,
    search: Entity<Field>,
    /// The card being looked at; `None` shows the list.
    shown: Option<i64>,
    rows: kit::RowNav,
    form: Option<Form>,
    /// The card waiting for the user to confirm its deletion.
    deleting: Option<i64>,
    /// Why the last deletion was refused.
    refused: Option<String>,
    confirm: FocusHandle,
    cancel: FocusHandle,
}

fn new_field(latin: bool, cx: &mut Context<Customers>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    // Typing changes the list and what the form says about the value.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Customers {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut this = Customers {
            db,
            book,
            cards: Ok(Vec::new()),
            search: new_field(false, cx),
            shown: None,
            rows: Default::default(),
            form: None,
            deleting: None,
            refused: None,
            confirm: cx.focus_handle(),
            cancel: cx.focus_handle(),
        };
        this.reload();
        this
    }

    fn open(&self) -> Result<BookDb, StoreError> {
        let number = self.book.as_deref().unwrap_or_default().parse()?;
        BusinessDb::open(&self.db)?.open_book(&number)
    }

    fn reload(&mut self) {
        self.cards = match self.book {
            Some(_) => self
                .open()
                .and_then(|book| book.list_customers())
                .map_err(|e| e.to_string()),
            None => Ok(Vec::new()),
        };
    }

    /// Back to the list, read again.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.refused = None;
        self.reload();
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.search.update(cx, |f, cx| f.set("", cx));
        self.visit(cx);
    }

    /// `AUDEN_DIALOG=detail`: the card with the lowest number that has an ID, for screenshots.
    pub fn show_first(&mut self, cx: &mut Context<Self>) {
        let cards = self.cards.as_deref().unwrap_or_default();
        let full = cards.iter().filter(|c| c.customer.tax_id.is_some());
        self.shown = full.map(|c| c.id).min();
        cx.notify();
    }

    /// The list and a card keep their own scroll positions.
    pub fn scroll_id(&self) -> &'static str {
        match self.shown {
            Some(_) => "customer-card",
            None => "customers",
        }
    }

    pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.book.is_none() {
            return;
        }
        let form = Form {
            name: new_field(false, cx),
            tax_id: new_field(true, cx),
            address: new_field(false, cx),
            city: new_field(false, cx),
            contact: new_field(false, cx),
            phone: new_field(true, cx),
            email: new_field(true, cx),
            payment_days: new_field(true, cx),
            withholding: new_field(true, cx),
            kind: 0,
            active: true,
            vat_dealer: 0,
            tried: false,
            failed: None,
            focus: cx.focus_handle(),
        };
        let first = form.name.focus_handle(cx);
        window.focus(&first, cx);
        kit::close_menu();
        self.form = Some(form);
        cx.notify();
    }

    /// `AUDEN_DIALOG=invalid`: the form with a wrong check digit, for screenshots.
    pub fn fill_invalid_sample(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.name.update(cx, |f, cx| f.set("מאפיית הגליל", cx));
            form.tax_id.update(cx, |f, cx| f.set("123456789", cx));
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.form = None;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let draft = form.draft(cx);
        if draft == Draft::default() {
            return;
        }
        let failed = match draft.check() {
            Err(_) => None,
            Ok(customer) => match self.open().and_then(|book| book.add_customer(&customer)) {
                Ok(_) => {
                    self.shown = None;
                    self.refused = None;
                    self.reload();
                    return self.close(cx);
                }
                Err(_) => Some("השמירה נכשלה, ספר העסק לא זמין לכתיבה".to_owned()),
            },
        };
        if let Some(form) = &mut self.form {
            form.tried = true;
            form.failed = failed;
        }
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.deleting else { return };
        match self.open().and_then(|book| book.delete_customer(id)) {
            Ok(()) => {
                self.shown = None;
                self.refused = None;
                self.reload();
            }
            Err(e @ (StoreError::CustomerInUse(_) | StoreError::CustomerNotFound(_))) => {
                self.refused = Some(e.to_string());
            }
            Err(_) => self.refused = Some("המחיקה נכשלה, ספר העסק לא זמין לכתיבה".to_owned()),
        }
        cx.notify();
    }

    /// The buttons beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.book.as_ref()?;
        let back = self.shown.map(|_| {
            kit::button("customers-back", t("חזרה לרשימה"), Variant::Standard)
                .on_click(cx.listener(|this, _, _, cx| this.visit(cx)))
        });
        // With no card yet the empty state holds the screen's one action.
        let none = self.cards.as_ref().is_ok_and(|cards| cards.is_empty());
        let add = (self.shown.is_none() && !none).then(|| {
            kit::button("add-customer-open", t("הוספת לקוח"), Variant::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx)))
        });
        Some(
            kit::row()
                .items_center()
                .gap(px(th::S_8))
                .children(back)
                .children(add)
                .into_any_element(),
        )
    }

    /// The "…" of one card.
    fn row_menu(&self, id: i64, stop: bool, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        kit::more_in_row(
            format!("card-more-{id}").into(),
            stop,
            vec![MenuItem::new(t("מחיקת כרטיס")).danger()],
            move |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.deleting = Some(id);
                    window.focus(&this.cancel, cx);
                    cx.notify();
                })
            },
        )
    }

    /// The row in focus and whether a record is open, for the keystroke tests.
    #[cfg(test)]
    pub fn row_focus(&self, window: &gpui::Window) -> (Option<i64>, bool) {
        (self.rows.focused(window), self.shown.is_some())
    }

    /// The page body.
    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return kit::no_business(Icon::People, "כרטיסי הלקוחות יופיעו אחרי בחירת עסק");
        }
        let cards = match &self.cards {
            Ok(cards) => cards,
            Err(error) => {
                return kit::banner(
                    Tone::Bad,
                    t("לא הצלחנו לקרוא את כרטיסי הלקוחות"),
                    Some(t(error)),
                );
            }
        };
        let refused = self
            .refused
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t(e), None));
        let shown = self.shown.and_then(|id| cards.iter().find(|c| c.id == id));
        let content = match shown {
            Some(card) => self.detail(card, cx),
            None if cards.is_empty() => kit::empty_state(
                Icon::People,
                t("עדיין אין כרטיסי לקוחות או ספקים"),
                Some(
                    kit::button("customers-first", t("הוספת לקוח ראשון"), Variant::Primary)
                        .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx))),
                ),
            ),
            None => self.list(cards, cx),
        };
        kit::groups().children(refused).child(content)
    }

    fn list(&self, cards: &[CustomerCard], cx: &mut Context<Self>) -> Div {
        let text = self.search.read(cx).text().to_owned();
        let search = kit::setting(t("חיפוש"))
            .sub(t("לפי שם, מספר כרטיס או ת\"ז"))
            .card(div().w(px(260.)).child(self.search.clone()));
        let shown: Vec<&CustomerCard> = cards.iter().filter(|c| matches(c, &text)).collect();
        let last = shown.len().saturating_sub(1);
        let ids: Vec<i64> = shown.iter().map(|c| c.id).collect();
        let nav = self.rows.rows(&ids, cx);
        let rows: Vec<Div> = nav
            .into_iter()
            .zip(shown)
            .enumerate()
            .map(|(n, (nav, card))| {
                let (id, customer) = (card.id, &card.customer);
                let mut about =
                    format!("כרטיס {} · {}", ltr(id.to_string()), customer.kind.label());
                if !customer.city.is_empty() {
                    about = format!("{about} · {}", customer.city);
                }
                let state = (!customer.active).then(|| kit::status(t("לא פעיל"), Tone::Neutral));
                let end = kit::row()
                    .items_center()
                    .gap(px(th::S_12))
                    .children(state)
                    .child(kit::icon(Icon::Chevron, 16., th::muted()));
                let open = kit::setting(t(&customer.name))
                    .icon(Icon::People)
                    .sub(t(&about))
                    .end(end);
                let current = nav.is_current();
                // The menu sits beside the clickable part, so opening it does not open the card.
                kit::row()
                    .items_center()
                    // Only the card's own corners, so the separators stay straight.
                    .when(n == 0, |d| d.rounded_t(px(th::R_POP)))
                    .when(n == last, |d| d.rounded_b(px(th::R_POP)))
                    .hover(kit::hover_row)
                    .child(
                        nav.attach(kit::ring_border(div().id(("card", id as u64))))
                            .flex_1()
                            .min_w(px(0.))
                            .rounded(px(th::R_CTL))
                            .cursor_pointer()
                            .active(kit::press_row)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.shown = Some(id);
                                this.refused = None;
                                cx.notify();
                            }))
                            .child(open),
                    )
                    .child(div().px(px(th::S_8)).child(self.row_menu(id, current, cx)))
            })
            .collect();
        let found = if rows.is_empty() {
            let clear = kit::clear_filter("customers-clear").on_click(
                cx.listener(|this, _, _, cx| this.search.update(cx, |f, cx| f.set("", cx))),
            );
            kit::no_results(t("אין כרטיס שמתאים לחיפוש"), clear)
        } else {
            kit::stack(rows)
        };
        kit::groups().child(search).child(found)
    }

    fn detail(&self, card: &CustomerCard, cx: &mut Context<Self>) -> Div {
        let customer = &card.customer;
        let head = kit::setting(t(&customer.name))
            .icon(Icon::People)
            .sub(t(customer.kind.label()))
            .card(self.row_menu(card.id, true, cx));
        let value = |label: &str, about: &str, value: String| {
            let value = if value.is_empty() {
                kit::para(t("לא הוזן"))
            } else {
                kit::para(value).text_color(th::ink())
            };
            kit::setting(t(label)).sub(t(about)).end(value)
        };
        let words = |text: &str| {
            if text.is_empty() {
                String::new()
            } else {
                t(text).into()
            }
        };
        let data = |text: &str| {
            if text.is_empty() {
                String::new()
            } else {
                ltr(text)
            }
        };
        let tax_id = customer.tax_id.as_ref().map_or("", |id| id.as_str());
        let rows = vec![
            value(
                "מספר כרטיס",
                "נקבע בספר בזמן ההוספה",
                data(&card.id.to_string()),
            ),
            value("ת\"ז או ח.פ", "המזהה שמופיע במסמכים", data(tax_id)),
            value("כתובת", "רחוב ומספר", words(&customer.address)),
            value("עיר", "יישוב למשלוח דואר", words(&customer.city)),
            value("איש קשר", "למי פונים בעסק", words(&customer.contact)),
            value("טלפון", "המספר ליצירת קשר", data(&customer.phone)),
            value("דוא\"ל", "הכתובת למשלוח מסמכים", data(&customer.email)),
            value(
                "תנאי תשלום",
                "ימים מתאריך המסמך עד הפרעון",
                t(&format!("{} ימים", ltr(customer.payment_days.to_string()))).into(),
            ),
            value(
                "ניכוי מס במקור",
                "האחוז שמנוכה מהתשלום",
                ltr(format!("{}%", customer.withholding)),
            ),
            value(
                "מצב הכרטיס",
                "האם הכרטיס בשימוש",
                t(if customer.active {
                    "פעיל"
                } else {
                    "לא פעיל"
                })
                .into(),
            ),
            value(
                "עוסק מורשה",
                "קובע אם חשבונית צריכה מספר הקצאה",
                t(dealer_label(customer.vat_dealer)).into(),
            ),
        ];
        kit::groups().child(head).child(kit::stack(rows))
    }

    /// The add form or the deletion question, when open. It covers the whole window.
    pub fn dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        self.form_view(cx).or_else(|| self.delete_view(cx))
    }

    fn delete_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let id = self.deleting?;
        let card = self.cards.as_ref().ok()?.iter().find(|c| c.id == id)?;
        let (ok, close) = (cx.entity(), cx.entity());
        let question = kit::Dialog {
            title: t("למחוק את הכרטיס?"),
            body: t(&format!(
                "הכרטיס של {} יימחק לצמיתות, אלא אם יש לו מסמכים או קבלות.",
                card.customer.name
            )),
            ok_label: t("מחיקת כרטיס"),
            danger: true,
            on_ok: std::rc::Rc::new(move |_, cx| ok.update(cx, |this, cx| this.delete(cx))),
            on_close: std::rc::Rc::new(move |_, cx| {
                close.update(cx, |this, cx| {
                    this.deleting = None;
                    cx.notify();
                })
            }),
        };
        Some(kit::dialog(&question, &self.confirm, &self.cancel))
    }

    fn form_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.form.as_ref()?;
        let draft = form.draft(cx);
        let dirty = draft != Draft::default();
        let errors = draft.shown_errors(form.tried);

        let view = cx.entity();
        let kind = kit::combo(
            "customer-kind",
            kit::choices(KINDS.map(|k| t(k.label()))),
            form.kind,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    if let Some(form) = &mut this.form {
                        form.kind = i;
                    }
                    cx.notify();
                })
            },
        );
        let view = cx.entity();
        let dealer = kit::combo(
            "customer-vat-dealer",
            kit::choices(DEALER.map(|(_, label)| t(label))),
            form.vat_dealer,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    if let Some(form) = &mut this.form {
                        form.vat_dealer = i;
                    }
                    cx.notify();
                })
            },
        );
        let active =
            kit::toggle("customer-active", form.active).on_click(cx.listener(|this, _, _, cx| {
                if let Some(form) = &mut this.form {
                    form.active = !form.active;
                }
                cx.notify();
            }));

        let text_row = |label: &str, hint: &str, error: Option<String>, field: &Entity<Field>| {
            let boxed = div()
                .w(px(260.))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" {
                        this.save(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(field.clone());
            kit::setting(t(label))
                .sub((!hint.is_empty()).then(|| t(hint)))
                .err(error.map(|e| t(&e)))
                .end(boxed)
        };
        let rows: Vec<Div> = vec![
            text_row("שם", "שדה חובה", errors.name, &form.name),
            kit::setting(t("סוג כרטיס")).end(kind),
            text_row(
                "ת\"ז או ח.פ",
                "8 או 9 ספרות, כולל ספרת ביקורת",
                errors.tax_id,
                &form.tax_id,
            ),
            text_row("כתובת", "", None, &form.address),
            text_row("עיר", "", None, &form.city),
            text_row("איש קשר", "", None, &form.contact),
            text_row("טלפון", "", None, &form.phone),
            text_row("דוא\"ל", "", None, &form.email),
            text_row(
                "תנאי תשלום בימים",
                "",
                errors.payment_days,
                &form.payment_days,
            ),
            text_row(
                "אחוז ניכוי מס במקור",
                "",
                errors.withholding,
                &form.withholding,
            ),
            kit::setting(t("עוסק מורשה")).end(dealer),
            kit::setting(t("כרטיס פעיל")).end(active),
        ];

        // The page's own add button is under the veil, so this is the one filled button in reach.
        let save = if dirty {
            kit::button("customer-save", t("שמירה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            kit::disabled_button("customer-save", t("שמירה"))
        };
        let cancel = kit::button("customer-cancel", t("ביטול"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let view = cx.entity();
        Some(kit::form_dialog(
            "add-customer",
            &form.focus,
            t("לקוח חדש"),
            [cancel, save],
            form.failed.as_deref().map(t),
            rows,
            move |cx| view.update(cx, |this, cx| this.close(cx)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, tax_id: &str) -> Draft {
        Draft {
            name: name.to_owned(),
            tax_id: tax_id.to_owned(),
            ..Draft::default()
        }
    }

    #[test]
    fn refusals_are_the_cores_hebrew_messages() {
        let mut bad = draft(" ", "123456789");
        bad.withholding = "101".to_owned();
        bad.payment_days = "-1".to_owned();
        let errors = bad.check().unwrap_err();
        assert_eq!(errors.name, Some(CustomerError::EmptyName.to_string()));
        assert_eq!(
            errors.tax_id.as_deref(),
            Some("ספרת הביקורת של ת\"ז או ח.פ 123456789 שגויה")
        );
        assert!(errors.withholding.is_some());
        assert!(errors.payment_days.is_some());
    }

    #[test]
    fn empty_optional_values_are_the_command_lines_defaults() {
        let customer = draft(" דוד ", "").check().unwrap();
        assert_eq!(customer.name, "דוד");
        assert_eq!(customer.tax_id, None);
        assert_eq!(customer.payment_days, 0);
        assert_eq!(customer.withholding, Default::default());
        assert!(customer.active);
    }

    #[test]
    fn search_finds_by_name_card_number_or_id() {
        let card = CustomerCard {
            id: 17,
            customer: draft("Cafe Gina", "513456780").check().unwrap(),
        };
        for hit in ["", "gina", " 17 ", "345678"] {
            assert!(matches(&card, hit), "{hit}");
        }
        assert!(!matches(&card, "99"));
    }
}
