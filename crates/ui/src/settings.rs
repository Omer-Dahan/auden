//! The settings of the open book: VAT rate, fiscal year, what documents print about the business
//! and what the home screen shows. One Save beside the title writes everything that changed.

use std::path::{Path, PathBuf};

use auden_core::account::AccountType;
use auden_core::document::{DocumentContent, DocumentError};
use auden_store::{BookDb, BusinessDb, HomeLayout, InstitutionKind, StoreError};
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, KeyDownEvent, SharedString, Window, div,
    prelude::*, px,
};

use crate::ai_settings::AiAssistant;
use crate::dashboard;
use crate::doc_new::{self, FormKey};
use crate::documents::day;
use crate::donation_settings;
use crate::field::{AccountPicker, Field, Picked};
use crate::home_settings;
use crate::kit::{self, Tone, Variant, t};

const MONTHS: [&str; 12] = [
    "ינואר",
    "פברואר",
    "מרץ",
    "אפריל",
    "מאי",
    "יוני",
    "יולי",
    "אוגוסט",
    "ספטמבר",
    "אוקטובר",
    "נובמבר",
    "דצמבר",
];
const MONTH_MENU: &str = "settings-month";
const KEYS: &str = "Enter לשדה הבא, Ctrl+Enter שמירה, Esc ביטול השינויים";

/// The page's values as typed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Draft {
    vat: String,
    /// 1 is January.
    month: u32,
    name: String,
    address: String,
    phone: String,
    email: String,
    home: HomeLayout,
    donation: donation_settings::Draft,
}

/// Basis points as a percentage, without trailing zeros.
fn percent(basis_points: u32) -> String {
    let (whole, part) = (basis_points / 100, basis_points % 100);
    match part {
        0 => whole.to_string(),
        p if p % 10 == 0 => format!("{whole}.{}", p / 10),
        p => format!("{whole}.{p:02}"),
    }
}

/// A percentage with up to two decimals as basis points, within the range the books accept.
fn basis_points(typed: &str) -> Result<u32, String> {
    let typed = typed.trim();
    let (whole, part) = typed.split_once('.').unwrap_or((typed, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || part.len() > 2 || !digits(whole) || !digits(part) {
        return Err("יש להקליד מספר בין 0 ל-99, עד שתי ספרות אחרי הנקודה".to_owned());
    }
    let rate = whole
        .parse::<u32>()
        .ok()
        .and_then(|w| w.checked_mul(100))
        .zip(format!("{part:0<2}").parse::<u32>().ok())
        .and_then(|(w, p)| w.checked_add(p))
        .unwrap_or(u32::MAX);
    DocumentContent::check_rate(rate).map_err(|e: DocumentError| e.to_string())?;
    Ok(rate)
}

/// One message per row that can be refused.
#[derive(Debug, Default, PartialEq, Eq)]
struct Errors {
    vat: Option<String>,
    name: Option<String>,
}

impl Draft {
    fn check(&self) -> Result<u32, Errors> {
        let rate = basis_points(&self.vat);
        let name = self
            .name
            .trim()
            .is_empty()
            .then(|| StoreError::EmptyPrintName.to_string());
        match (rate, name) {
            (Ok(rate), None) => Ok(rate),
            (rate, name) => Err(Errors {
                vat: rate.err(),
                name,
            }),
        }
    }
}

fn open(db: &Path, number: &str) -> Result<BookDb, StoreError> {
    BusinessDb::open(db)?.open_book(&number.parse()?)
}

/// What the book holds now, and whether its dealer is exempt from charging VAT.
fn read(db: &Path, number: &str) -> Result<(Draft, bool), StoreError> {
    let book = open(db, number)?;
    let stored = book.settings()?.vat_rate;
    let profile = book.profile()?;
    let draft = Draft {
        vat: percent(stored),
        month: profile.fiscal_start_month,
        name: profile.header.name,
        address: profile.header.address,
        phone: profile.header.phone,
        email: profile.header.email,
        home: book.home_layout()?,
        donation: donation_settings::Draft::new(&book.institution()?),
    };
    Ok((draft, book.vat_rate()? != stored))
}

/// Writes the page's values over the book's, leaving what the page does not show.
fn write(db: &Path, number: &str, draft: &Draft, vat_rate: u32) -> Result<(), StoreError> {
    let book = open(db, number)?;
    let mut setup = book.setup()?;
    setup.settings.vat_rate = vat_rate;
    // A refused date never reaches here: `check` runs first.
    if let Ok(institution) = draft.donation.check() {
        setup.institution = institution;
    }
    let profile = &mut setup.profile;
    profile.fiscal_start_month = draft.month;
    profile.header.name = draft.name.clone();
    profile.header.address = draft.address.clone();
    profile.header.phone = draft.phone.clone();
    profile.header.email = draft.email.clone();
    book.save_setup(&setup)?;
    if setup.institution.kind.is_some() {
        donation_settings::ensure_receipt_types(&book)?;
    }
    book.save_home_layout(&draft.home)
}

const TABS: [&str; 2] = ["העסק", "עוזר AI"];

pub struct Settings {
    /// The assistant's settings, the second view of the page.
    ai: Entity<AiAssistant>,
    assistant: bool,
    /// The page was just opened: the focus goes past the tabs to the first field.
    land: bool,
    db: PathBuf,
    book: Option<String>,
    /// The values as stored; `Err` when the book cannot be read.
    stored: Result<Draft, String>,
    exempt: bool,
    month: u32,
    home: HomeLayout,
    /// The figures the home screen preview draws.
    preview: Result<dashboard::Data, String>,
    vat: Entity<Field>,
    name: Entity<Field>,
    address: Entity<Field>,
    phone: Entity<Field>,
    email: Entity<Field>,
    institution: Option<InstitutionKind>,
    pub tax_file: Entity<Field>,
    pub from: Entity<Field>,
    pub until: Entity<Field>,
    pub account: Entity<AccountPicker>,
    donation_account: Option<u32>,
    tried: bool,
    failed: Option<String>,
    /// Escape was pressed once on a page with changes.
    leaving: bool,
}

impl Settings {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let ai = cx.new(|cx| AiAssistant::new(db.clone(), book.clone(), cx));
        cx.observe(&ai, |_, _, cx| cx.notify()).detach();
        let mut field = |latin| {
            let field = cx.new(|cx| Field::new(latin, cx));
            // Typing lights Save and changes what the rows say.
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let (tax_file, from, until) = (field(false), field(true), field(true));
        let account = cx.new(|cx| AccountPicker::new("לא נבחר", cx));
        cx.subscribe(&account, |this: &mut Settings, _, picked: &Picked, cx| {
            this.donation_account = picked.0;
            cx.notify();
        })
        .detach();
        let mut field = |latin| {
            let field = cx.new(|cx| Field::new(latin, cx));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let mut this = Settings {
            ai,
            assistant: false,
            land: false,
            db,
            book,
            stored: Err(String::new()),
            exempt: false,
            month: 1,
            home: HomeLayout::default(),
            preview: Err(String::new()),
            vat: field(true),
            name: field(false),
            address: field(false),
            phone: field(true),
            email: field(true),
            institution: None,
            tax_file,
            from,
            until,
            account,
            donation_account: None,
            tried: false,
            failed: None,
            leaving: false,
        };
        this.visit(cx);
        this
    }

    /// The stored values again; what was typed and not saved is dropped.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let read = match &self.book {
            Some(number) => read(&self.db, number).map_err(|e| e.to_string()),
            None => Err("לא נבחר עסק".to_owned()),
        };
        let (stored, exempt) = match read {
            Ok((draft, exempt)) => (Ok(draft), exempt),
            Err(e) => (Err(e), false),
        };
        let shown = stored.as_ref().cloned().unwrap_or_default();
        self.month = shown.month.max(1);
        self.home = shown.home.clone();
        let today = chrono::Local::now().date_naive();
        self.preview = dashboard::load(&self.db, self.book.as_deref(), today);
        for (field, value) in [
            (&self.vat, &shown.vat),
            (&self.name, &shown.name),
            (&self.address, &shown.address),
            (&self.phone, &shown.phone),
            (&self.email, &shown.email),
            (&self.tax_file, &shown.donation.tax_file),
            (&self.from, &shown.donation.from),
            (&self.until, &shown.donation.until),
        ] {
            field.update(cx, |f, cx| f.set(value, cx));
        }
        self.institution = shown.donation.kind;
        self.donation_account = shown.donation.account;
        let accounts = self
            .book
            .as_ref()
            .and_then(|number| open(&self.db, number).ok()?.list_accounts().ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.kind == AccountType::Income || Some(a.code) == shown.donation.account)
            .map(|a| (a.code, a.name))
            .collect();
        self.account
            .update(cx, |p, cx| p.show(accounts, shown.donation.account, cx));
        self.stored = stored;
        self.exempt = exempt;
        self.tried = false;
        self.failed = None;
        self.leaving = false;
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book.clone();
        self.ai.update(cx, |ai, cx| ai.open_book(book, cx));
        self.visit(cx);
    }

    /// The page is opened from the navigation.
    pub fn enter(&mut self, cx: &mut Context<Self>) {
        self.assistant = false;
        self.land = true;
        self.visit(cx);
    }

    pub fn show_assistant(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.assistant = true;
        self.land = false;
        self.ai.update(cx, |ai, cx| ai.visit(cx));
        cx.notify();
    }

    pub fn take_land(&mut self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        std::mem::take(&mut self.land).then(|| self.vat.focus_handle(cx))
    }

    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |f: &Entity<Field>| f.read(cx).text().to_owned();
        Draft {
            vat: text(&self.vat),
            month: self.month,
            name: text(&self.name),
            address: text(&self.address),
            phone: text(&self.phone),
            email: text(&self.email),
            home: self.home.clone(),
            donation: self.donation_draft(cx),
        }
    }

    pub fn donation_draft(&self, cx: &gpui::App) -> donation_settings::Draft {
        let text = |f: &Entity<Field>| f.read(cx).text().to_owned();
        donation_settings::Draft {
            kind: self.institution,
            tax_file: text(&self.tax_file),
            from: text(&self.from),
            until: text(&self.until),
            account: self.donation_account,
        }
    }

    pub fn set_institution_kind(&mut self, kind: Option<InstitutionKind>, cx: &mut Context<Self>) {
        self.institution = kind;
        cx.notify();
    }

    /// The keys of the page that act before the focused control sees them.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.assistant {
            let taken = self
                .ai
                .update(cx, |ai, cx| ai.screen_key(event, window, cx));
            if taken {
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
            Some(FormKey::Next) => {
                let mut fields = vec![
                    &self.vat,
                    &self.name,
                    &self.address,
                    &self.phone,
                    &self.email,
                ];
                // Drawn only for a public institution; an absent box is never focused.
                if self.institution.is_some() {
                    fields.extend([&self.tax_file, &self.from, &self.until]);
                }
                let boxes: Vec<_> = fields.into_iter().map(|f| f.focus_handle(cx)).collect();
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// Drops what was typed and not saved, on the second press.
    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.assistant || !doc_new::is_escape(event) || !self.dirty(cx) {
            return;
        }
        if self.leaving {
            self.visit(cx);
        } else {
            self.leaving = true;
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// The home screen as edited; Save stores it.
    pub fn set_home(&mut self, home: HomeLayout, cx: &mut Context<Self>) {
        self.home = home;
        cx.notify();
    }

    pub(crate) fn dirty(&self, cx: &gpui::App) -> bool {
        self.stored.as_ref().is_ok_and(|s| *s != self.draft(cx))
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.dirty(cx) {
            return;
        }
        let Some(number) = &self.book else { return };
        let draft = self.draft(cx);
        self.tried = true;
        self.failed = None;
        if let (Ok(rate), Ok(_)) = (draft.check(), draft.donation.check()) {
            match write(&self.db, number, &draft, rate) {
                // Read back, so the page shows what was stored (trimmed, normalised).
                Ok(()) => return self.visit(cx),
                Err(_) => {
                    self.failed = Some("השמירה נכשלה, קובץ הספר לא זמין לכתיבה".to_owned());
                }
            }
        }
        cx.notify();
    }

    /// `AUDEN_DIALOG=changed|saved|invalid|month|home-changed|home-saved|home-off`: a scripted
    /// run, for screenshots and checks.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        if step.starts_with("ai-") {
            self.show_assistant(cx);
            self.ai.update(cx, |ai, cx| ai.script(step, cx));
            return;
        }
        match step {
            "changed" | "saved" => {
                self.vat.update(cx, |f, cx| f.set("17", cx));
                if step == "saved" {
                    self.save(cx);
                }
            }
            "invalid" => {
                self.vat.update(cx, |f, cx| f.set("120", cx));
                self.name.update(cx, |f, cx| f.set("", cx));
                self.save(cx);
            }
            // Only the shell's demo book gets this far with these.
            "donation" => {
                self.institution = Some(InstitutionKind::Association);
                let today = chrono::Local::now().date_naive();
                let until = day(today + chrono::Days::new(45));
                for (field, text) in [
                    (&self.tax_file, "935000017"),
                    (&self.from, "01/01/2025"),
                    (&self.until, until.as_str()),
                ] {
                    field.update(cx, |f, cx| f.set(text, cx));
                }
                let income = self.book.as_ref().and_then(|number| {
                    let accounts = open(&self.db, number).ok()?.list_accounts().ok()?;
                    accounts.into_iter().find(|a| a.kind == AccountType::Income)
                });
                self.donation_account = income.map(|a| a.code);
                self.save(cx);
            }
            "month" => kit::open_menu(MONTH_MENU.into()),
            "home-changed" | "home-saved" => {
                self.set_home(home_settings::sample(), cx);
                if step == "home-saved" {
                    self.save(cx);
                }
            }
            "home-off" => {
                self.set_home(home_settings::nothing(&self.home), cx);
                self.save(cx);
            }
            _ => {}
        }
    }

    /// Save, beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.stored.as_ref().ok()?;
        if self.assistant {
            return None;
        }
        let save = if self.dirty(cx) {
            kit::button("settings-save", t("שמירה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            kit::disabled_button("settings-save", t("שמירה"))
        };
        Some(save.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let tabs = kit::tabs(
            "settings-tabs",
            TABS.map(t).to_vec(),
            usize::from(self.assistant),
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    if i == 1 {
                        this.show_assistant(cx);
                    } else {
                        kit::close_menu();
                        this.assistant = false;
                        cx.notify();
                    }
                })
            },
        );
        let page = if self.assistant {
            self.ai.update(cx, |ai, cx| ai.body(cx))
        } else {
            self.book_settings(cx)
        };
        kit::groups().child(tabs).child(page)
    }

    fn book_settings(&mut self, cx: &mut Context<Self>) -> Div {
        if let Err(e) = &self.stored {
            let title = t("אי אפשר לקרוא את הגדרות הספר");
            return kit::banner(Tone::Bad, title, Some(t(e)));
        }
        // A wrong rate is named while typing, an empty name once Save was tried.
        let mut errors = self.draft(cx).check().err().unwrap_or_default();
        if !self.tried {
            errors.name = None;
        }

        let donations = donation_settings::section(self, cx);
        let row = |title: &str, hint: &str, error: Option<String>| {
            kit::setting(t(title))
                .sub((!hint.is_empty()).then(|| t(hint)))
                .err(error.map(|e| t(&e)))
        };
        let text_row =
            |title, hint, error, control: Div| row(title, hint, error).end(control.w(px(260.)));

        let vat_hint = if self.exempt {
            "העסק פטור ממע\"מ, לכן במסמכים לא מחושב מע\"מ"
        } else {
            "חל על מסמכים חדשים, מסמכים שהופקו לא משתנים"
        };
        let view = cx.entity();
        let month = kit::combo(
            MONTH_MENU,
            kit::choices(MONTHS.map(t)),
            (self.month - 1) as usize,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.month = i as u32 + 1;
                    cx.notify();
                })
            },
        );
        let percent_sign: SharedString = "%".into();
        let books = kit::group(t("מע\"מ ושנת מס")).child(kit::stack(vec![
            row("שיעור מע\"מ", vat_hint, errors.vat)
                .end(kit::number(boxed(&self.vat), percent_sign)),
            row("תחילת שנת המס", "החודש הראשון בשנת המס של העסק", None).end(month),
        ]));
        let print = kit::group(t("פרטים להדפסה")).child(kit::stack(vec![
            text_row(
                "שם להדפסה",
                "מופיע בראש כל מסמך",
                errors.name,
                boxed(&self.name),
            ),
            text_row("כתובת", "", None, boxed(&self.address)),
            text_row("טלפון", "", None, boxed(&self.phone)),
            text_row("דוא\"ל", "", None, boxed(&self.email)),
        ]));
        let failed = self
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t(e), None));
        let home = home_settings::section(&self.home, &self.preview, cx);
        let leaving = (self.leaving && self.dirty(cx)).then(|| {
            let what = t("לחיצה נוספת על Esc תבטל את מה שהוקלד");
            kit::banner(Tone::Warn, t("השינויים עוד לא נשמרו"), Some(what))
        });
        kit::groups()
            .children(failed)
            .children(leaving)
            .child(books)
            .child(print)
            .child(donations)
            .child(home)
            .child(kit::note(t(KEYS)))
    }
}

fn boxed(field: &Entity<Field>) -> Div {
    div().child(field.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use auden_core::business::{Business, BusinessType};

    #[test]
    fn a_rate_is_read_and_shown_as_a_percentage() {
        for (typed, rate) in [("0", 0), ("18", 1800), (" 17.5 ", 1750), ("99", 9900)] {
            assert_eq!(basis_points(typed), Ok(rate));
            assert_eq!(basis_points(&percent(rate)), Ok(rate));
        }
        assert_eq!(percent(1705), "17.05");
        for typed in ["", "-1", "99.01", "100", "17.555", "שמונה", "99999999999"] {
            assert!(basis_points(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn saved_values_are_read_back_and_the_rest_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("auden.db");
        let kind = BusinessType::Exempt;
        let number = "513456780";
        BusinessDb::open(&db)
            .unwrap()
            .add_business(&Business {
                name: "נגרות אלון".to_owned(),
                number: number.parse().unwrap(),
                kind,
                address: String::new(),
                phone: String::new(),
                email: String::new(),
                start_year: None,
                active: true,
                vat_status: kind.default_vat_status(),
            })
            .unwrap();
        let (mut draft, exempt) = read(&db, number).unwrap();
        assert!(exempt);
        draft.vat = "17".to_owned();
        draft.month = 4;
        draft.phone = "03-5550100".to_owned();
        draft.home = home_settings::sample();
        write(&db, number, &draft, draft.check().unwrap()).unwrap();
        assert_eq!(read(&db, number).unwrap().0, draft);
        let header = open(&db, number).unwrap().profile().unwrap().header;
        assert_eq!(header.number, number);
    }
}
