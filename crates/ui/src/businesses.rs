//! Managing the list of businesses (רשימת עוסקים) from the launcher: the dialog that adds or
//! edits one, and the deletion question.

use std::rc::Rc;

use auden_core::business::{Business, BusinessError, BusinessNumber, BusinessType, VatStatus};
use auden_store::{BusinessDb, StoreError};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Window, div, prelude::*, px,
};

use crate::field::Field;
use crate::kit::{self, Tone, Variant, ltr, t};
use crate::launcher::{Event, Launcher, menu_id};
use crate::theme as th;

const KINDS: [BusinessType; 3] = [
    BusinessType::Licensed,
    BusinessType::Exempt,
    BusinessType::Company,
];
const VAT: [VatStatus; 2] = [VatStatus::Liable, VatStatus::Exempt];

/// The dialog's values as typed.
#[derive(Default, Clone, PartialEq)]
struct Draft {
    name: String,
    number: String,
    kind: usize,
    address: String,
    phone: String,
    email: String,
    year: String,
    /// `None` follows the business type.
    vat: Option<VatStatus>,
}

/// One message per row that can be refused, and one for a failure that belongs to no row.
#[derive(Default, Debug, PartialEq)]
struct Errors {
    name: Option<String>,
    number: Option<String>,
    year: Option<String>,
    save: Option<String>,
}

impl Draft {
    /// The form pre-filled with a registered business.
    fn of(business: &Business) -> Self {
        let vat = business.vat_status;
        Draft {
            name: business.name.clone(),
            number: business.number.as_str().to_owned(),
            kind: KINDS.iter().position(|k| *k == business.kind).unwrap_or(0),
            address: business.address.clone(),
            phone: business.phone.clone(),
            email: business.email.clone(),
            year: business
                .start_year
                .map_or_else(String::new, |y| y.to_string()),
            vat: (vat != business.kind.default_vat_status()).then_some(vat),
        }
    }

    fn kind(&self) -> BusinessType {
        KINDS[self.kind]
    }

    fn vat(&self) -> VatStatus {
        self.vat.unwrap_or(self.kind().default_vat_status())
    }

    /// The command line's rules. `taken` are the numbers already registered.
    fn check(&self, taken: &[Business]) -> Result<Business, Errors> {
        let mut errors = Errors::default();
        let name = self.name.trim();
        if name.is_empty() {
            errors.name = Some(BusinessError::EmptyName.to_string());
        }
        let number = match BusinessNumber::parse(&self.number, self.kind()) {
            Ok(n) if taken.iter().any(|b| b.number == n) => {
                errors.number = Some(StoreError::DuplicateNumber(n).to_string());
                None
            }
            Ok(n) => Some(n),
            Err(e) => {
                errors.number = Some(e.to_string());
                None
            }
        };
        let year = match self.year.trim() {
            "" => None,
            y => {
                let year = y.parse::<u16>().ok().filter(|_| y.len() == 4);
                if year.is_none() {
                    errors.year = Some("שנת התחלה היא מספר בן 4 ספרות".to_owned());
                }
                year
            }
        };
        match number {
            Some(number) if errors == Errors::default() => Ok(Business {
                name: name.to_owned(),
                number,
                kind: self.kind(),
                address: self.address.trim().to_owned(),
                phone: self.phone.trim().to_owned(),
                email: self.email.trim().to_owned(),
                start_year: year,
                active: true,
                vat_status: self.vat(),
            }),
            _ => Err(errors),
        }
    }

    /// What to show while typing: after a Save attempt everything, before it only what is already
    /// certainly wrong (a full length number).
    fn shown_errors(&self, taken: &[Business], tried: bool) -> Errors {
        let errors = self.check(taken).err().unwrap_or_default();
        if tried {
            return errors;
        }
        Errors {
            number: errors
                .number
                .filter(|_| self.number.trim().chars().count() >= 9),
            ..Errors::default()
        }
    }
}

pub(crate) struct Form {
    /// The registered business being edited, `None` when adding one.
    editing: Option<Business>,
    /// The book file is named after the number, so with a book it stays.
    number_locked: bool,
    /// The values the dialog opened with.
    pristine: Draft,
    name: Entity<Field>,
    number: Entity<Field>,
    address: Entity<Field>,
    phone: Entity<Field>,
    email: Entity<Field>,
    year: Entity<Field>,
    kind: usize,
    vat: Option<VatStatus>,
    tried: bool,
    failed: Option<String>,
    focus: FocusHandle,
}

impl Form {
    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |f: &Entity<Field>| f.read(cx).text().to_owned();
        Draft {
            name: text(&self.name),
            number: text(&self.number),
            kind: self.kind,
            address: text(&self.address),
            phone: text(&self.phone),
            email: text(&self.email),
            year: text(&self.year),
            vat: self.vat,
        }
    }
}

/// A deletion the user asked for: either still a question, or the reason it was refused.
pub(crate) struct Deletion {
    number: BusinessNumber,
    refused: Option<String>,
}

impl Launcher {
    pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_form(None, window, cx);
    }

    pub(crate) fn open_edit(
        &mut self,
        number: &BusinessNumber,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(business) = self.find(number.as_str()).cloned() {
            self.show_form(Some(business), window, cx);
        }
    }

    fn show_form(
        &mut self,
        editing: Option<Business>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pristine = editing.as_ref().map(Draft::of).unwrap_or_default();
        let number_locked = editing.as_ref().is_some_and(|b| {
            // When that cannot be told, the number stays as it is.
            BusinessDb::open(&self.db)
                .and_then(|db| db.book_path(&b.number))
                .map_or(true, |path| path.exists())
        });
        let mut field = |latin, value: &str| {
            let field = cx.new(|cx| Field::new(latin, cx));
            field.update(cx, |f, cx| f.set(value, cx));
            // Typing changes what the dialog says about the value.
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let form = Form {
            name: field(false, &pristine.name),
            number: field(true, &pristine.number),
            address: field(false, &pristine.address),
            phone: field(true, &pristine.phone),
            email: field(true, &pristine.email),
            year: field(true, &pristine.year),
            kind: pristine.kind,
            vat: pristine.vat,
            tried: false,
            failed: None,
            focus: cx.focus_handle(),
            number_locked,
            editing,
            pristine,
        };
        let first = form.name.focus_handle(cx);
        window.focus(&first, cx);
        kit::close_menu();
        self.deletion = None;
        self.form = Some(form);
        cx.notify();
    }

    /// `AUDEN_DIALOG=menu|edit|delete`: the first row's menu and what it leads to, and
    /// `filter|nomatch`: a search that keeps one business or none. For screenshots.
    pub fn script_first(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(number) = self.taken().first().map(|b| b.number.clone()) else {
            return;
        };
        match step {
            "filter" => self.script_search("אלון", cx),
            "nomatch" => self.script_search("zzz", cx),
            "menu" => kit::open_menu(menu_id(&number)),
            "edit" => self.open_edit(&number, window, cx),
            "delete" => self.ask_delete(&number, window, cx),
            _ => {}
        }
    }

    /// The registered businesses whose numbers the form may not use.
    fn others(&self, form: &Form) -> Vec<Business> {
        let own = form.editing.as_ref().map(|b| &b.number);
        let others = self.taken().iter().filter(|b| Some(&b.number) != own);
        others.cloned().collect()
    }

    /// `AUDEN_DIALOG=invalid`: the dialog as it looks with a wrong check digit, for screenshots.
    pub fn fill_invalid_sample(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.name.update(cx, |f, cx| f.set("מאפיית הגליל", cx));
            form.number.update(cx, |f, cx| f.set("123456789", cx));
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
        if draft == form.pristine {
            return;
        }
        let failed = match draft.check(&self.others(form)) {
            Err(_) => None,
            Ok(mut business) => {
                let saved = BusinessDb::open(&self.db).and_then(|db| match &form.editing {
                    Some(old) => {
                        business.active = old.active;
                        db.update_business(&old.number, &business)
                    }
                    None => db.add_business(&business),
                });
                match saved {
                    Ok(()) => {
                        self.reload();
                        self.close(cx);
                        cx.emit(Event::Changed);
                        return;
                    }
                    // Another program changed the registry or the books since they were read.
                    Err(e @ (StoreError::DuplicateNumber(_) | StoreError::NumberHasBook)) => {
                        Some(e.to_string())
                    }
                    Err(_) => Some("השמירה נכשלה, קובץ העוסקים לא זמין לכתיבה".to_owned()),
                }
            }
        };
        if let Some(form) = &mut self.form {
            form.tried = true;
            form.failed = failed;
        }
        cx.notify();
    }

    /// The form or the deletion question, when open. It covers the whole window.
    pub fn dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        self.form_view(cx).or_else(|| self.delete_view(cx))
    }

    fn form_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.form.as_ref()?;
        let draft = form.draft(cx);
        let dirty = draft != form.pristine;
        let errors = draft.shown_errors(&self.others(form), form.tried);
        let failed = errors.save.or_else(|| form.failed.clone());

        let kind = kit::combo(
            "add-kind",
            kit::choices(KINDS.map(|k| t(k.label()))),
            form.kind,
            {
                let view = cx.entity();
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(form) = &mut this.form {
                            form.kind = i;
                        }
                        cx.notify();
                    })
                }
            },
        );
        let vat = kit::combo(
            "add-vat",
            kit::choices(VAT.map(|v| t(v.label()))),
            usize::from(draft.vat() == VatStatus::Exempt),
            {
                let view = cx.entity();
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(form) = &mut this.form {
                            form.vat = Some(VAT[i]);
                        }
                        cx.notify();
                    })
                }
            },
        );

        let boxed = |field: &Entity<Field>| {
            div()
                .w(px(260.))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" {
                        this.save(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(field.clone())
        };
        let text_row = |label: &str, hint: &str, error: Option<String>, field| {
            kit::setting(t(label))
                .sub((!hint.is_empty()).then(|| t(hint)))
                .err(error.map(|e| t(&e)))
                .end(boxed(field))
        };
        let number_hint = if draft.kind() == BusinessType::Company {
            "9 ספרות, כולל ספרת ביקורת"
        } else {
            "8 או 9 ספרות, כולל ספרת ביקורת"
        };
        let rows: Vec<Div> = vec![
            text_row("שם העסק", "שדה חובה", errors.name, &form.name),
            if form.number_locked {
                kit::setting(t("מספר עוסק או ח.פ"))
                    .sub(t("לעסק כבר יש ספר חשבונות, לכן המספר לא משתנה"))
                    .err(errors.number.map(|e| t(&e)))
                    .end(kit::para(t(&ltr(&draft.number))).text_color(th::ink()))
            } else {
                text_row("מספר עוסק או ח.פ", number_hint, errors.number, &form.number)
            },
            kit::setting(t("סוג עוסק")).end(kind),
            kit::setting(t("מצב מע\"מ")).end(vat),
            text_row("כתובת", "", None, &form.address),
            text_row("טלפון", "", None, &form.phone),
            text_row("דוא\"ל", "", None, &form.email),
            text_row("שנת התחלה", "", errors.year, &form.year),
        ];
        let save = if dirty {
            kit::button("add-save", t("שמירה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            kit::disabled_button("add-save", t("שמירה"))
        };
        let cancel = kit::button("add-cancel", t("ביטול"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let view = cx.entity();
        Some(kit::form_dialog(
            "add-business",
            &form.focus,
            t(if form.editing.is_some() {
                "עריכת פרטים"
            } else {
                "עסק חדש"
            }),
            [cancel, save],
            failed.map(|e| t(&e)),
            rows,
            move |cx| view.update(cx, |this, cx| this.close(cx)),
        ))
    }

    fn delete_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let deletion = self.deletion.as_ref().filter(|d| d.refused.is_none())?;
        let business = self.find(deletion.number.as_str())?;
        let (ok, close) = (cx.entity(), cx.entity());
        let question = kit::Dialog {
            title: t("למחוק את העסק?"),
            body: t(&format!(
                "העסק {}, מספר {}, יימחק מרשימת העוסקים לצמיתות.",
                business.name,
                ltr(business.number.as_str())
            )),
            ok_label: t("מחיקת העסק"),
            danger: true,
            on_ok: Rc::new(move |_, cx| ok.update(cx, |this, cx| this.delete(cx))),
            on_close: Rc::new(move |_, cx| {
                close.update(cx, |this, cx| {
                    // A refusal stays on the screen.
                    this.deletion.take_if(|d| d.refused.is_none());
                    cx.notify();
                })
            }),
        };
        Some(kit::dialog(&question, &self.confirm, &self.cancel))
    }

    /// Asks before deleting, unless the answer is already known to be no.
    pub(crate) fn ask_delete(
        &mut self,
        number: &BusinessNumber,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refused = BusinessDb::open(&self.db)
            .and_then(|db| db.check_deletable(number))
            .err()
            .map(|e| refusal_message(&e));
        if refused.is_none() {
            window.focus(&self.cancel, cx);
        }
        self.deletion = Some(Deletion {
            number: number.clone(),
            refused,
        });
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(deletion) = &mut self.deletion else {
            return;
        };
        let deleted =
            BusinessDb::open(&self.db).and_then(|db| db.delete_business(&deletion.number));
        match deleted {
            Ok(()) => self.deletion = None,
            Err(e) => deletion.refused = Some(refusal_message(&e)),
        }
        self.reload();
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// Why the business on this card was not deleted, shown right above it.
    pub(crate) fn refusal(&self, number: &BusinessNumber, cx: &mut Context<Self>) -> Option<Div> {
        let deletion = self.deletion.as_ref().filter(|d| d.number == *number)?;
        let reason = deletion.refused.as_ref()?;
        let close = kit::button("delete-refused-close", t("הבנתי"), Variant::Standard).on_click(
            cx.listener(|this, _, _, cx| {
                this.deletion = None;
                cx.notify();
            }),
        );
        let title = t("אי אפשר למחוק את העסק");
        Some(kit::banner(Tone::Bad, title, Some(t(reason))).child(close))
    }
}

fn refusal_message(error: &StoreError) -> String {
    match error {
        StoreError::BookNotEmpty => error.to_string(),
        _ => "המחיקה נכשלה, קובצי הנתונים לא זמינים".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, number: &str) -> Draft {
        Draft {
            name: name.to_owned(),
            number: number.to_owned(),
            ..Draft::default()
        }
    }

    #[test]
    fn refusals_are_the_cores_hebrew_messages() {
        let errors = draft(" ", "123456789").check(&[]).unwrap_err();
        assert_eq!(errors.name.as_deref(), Some("שם העסק הוא שדה חובה"));
        assert_eq!(
            errors.number.as_deref(),
            Some("ספרת הביקורת של המספר 123456789 שגויה")
        );
    }

    #[test]
    fn a_registered_number_is_refused() {
        let first = draft("א", "513456780").check(&[]).unwrap();
        let errors = draft("ב", "513456780").check(&[first]).unwrap_err();
        assert_eq!(
            errors.number.as_deref(),
            Some("כבר קיים עסק עם המספר 513456780")
        );
    }

    #[test]
    fn typing_is_not_refused_before_the_number_is_complete() {
        assert_eq!(
            draft("", "1234").shown_errors(&[], false),
            Errors::default()
        );
        assert!(
            draft("", "123456789")
                .shown_errors(&[], false)
                .number
                .is_some()
        );
        assert!(draft("", "1234").shown_errors(&[], true).number.is_some());
    }

    #[test]
    fn editing_starts_from_the_registered_details() {
        let mut business = draft("א", "513456780").check(&[]).unwrap();
        business.start_year = Some(2019);
        business.active = false;
        assert_eq!(
            Draft::of(&business).check(&[]).unwrap(),
            Business {
                active: true,
                ..business
            }
        );
    }
}
