//! The settings of the open book: VAT rate, fiscal year, what documents print about the business
//! and what the home screen shows. One Save beside the title writes everything that changed.

use std::path::{Path, PathBuf};

use auden_core::document::{DocumentContent, DocumentError};
use auden_store::{BookDb, BookSettings, BusinessDb, HomeLayout, StoreError};
use gpui::{AnyElement, Context, Div, Entity, KeyDownEvent, SharedString, div, prelude::*, px};

use crate::dashboard;
use crate::field::Field;
use crate::home_settings;
use crate::kit::{self, Icon, Tone, Variant, t};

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
    };
    Ok((draft, book.vat_rate()? != stored))
}

/// Writes the page's values over the book's, leaving what the page does not show.
fn write(db: &Path, number: &str, draft: &Draft, vat_rate: u32) -> Result<(), StoreError> {
    let book = open(db, number)?;
    let settings = BookSettings {
        vat_rate,
        ..book.settings()?
    };
    let mut profile = book.profile()?;
    profile.fiscal_start_month = draft.month;
    profile.header.name = draft.name.clone();
    profile.header.address = draft.address.clone();
    profile.header.phone = draft.phone.clone();
    profile.header.email = draft.email.clone();
    book.save_settings_and_profile(&settings, &profile)?;
    book.save_home_layout(&draft.home)
}

pub struct Settings {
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
    tried: bool,
    failed: Option<String>,
}

impl Settings {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut field = |latin| {
            let field = cx.new(|cx| Field::new(latin, cx));
            // Typing lights Save and changes what the rows say.
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let mut this = Settings {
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
            tried: false,
            failed: None,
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
        ] {
            field.update(cx, |f, cx| f.set(value, cx));
        }
        self.stored = stored;
        self.exempt = exempt;
        self.tried = false;
        self.failed = None;
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.visit(cx);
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
        }
    }

    /// The home screen as edited; Save stores it.
    pub fn set_home(&mut self, home: HomeLayout, cx: &mut Context<Self>) {
        self.home = home;
        cx.notify();
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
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
        if let Ok(rate) = draft.check() {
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
        let save = if self.dirty(cx) {
            kit::button("settings-save", t("שמירה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            kit::disabled_button("settings-save", t("שמירה"))
        };
        Some(save.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if let Err(e) = &self.stored {
            let title = t("אי אפשר לקרוא את הגדרות הספר");
            return kit::empty_state(Icon::Sliders, title, t(e));
        }
        // A wrong rate is named while typing, an empty name once Save was tried.
        let mut errors = self.draft(cx).check().err().unwrap_or_default();
        if !self.tried {
            errors.name = None;
        }

        let boxed = |field: &Entity<Field>| {
            div()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" {
                        this.save(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(field.clone())
        };
        let row = |title: &str, hint: &str, error: Option<String>| {
            kit::setting(t(title))
                .sub((!hint.is_empty()).then(|| t(hint)))
                .err(error.map(|e| t(&e)))
        };
        let text_row =
            |title, hint, error, field| row(title, hint, error).end(boxed(field).w(px(260.)));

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
            text_row("שם להדפסה", "מופיע בראש כל מסמך", errors.name, &self.name),
            text_row("כתובת", "", None, &self.address),
            text_row("טלפון", "", None, &self.phone),
            text_row("דוא\"ל", "", None, &self.email),
        ]));
        let failed = self
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t(e), None));
        let home = home_settings::section(&self.home, &self.preview, cx);
        kit::groups()
            .children(failed)
            .child(books)
            .child(print)
            .child(home)
    }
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
