//! The bar across the top of a business's workspace: the business name on the start side, a divider
//! and the command categories beside it, each opening a drop-down of its commands. Commands
//! without a screen yet are listed dimmed, the screen already open is checked, and a command with
//! a global shortcut shows its key.
//!
//! Keyboard, on a category: Left / Right move between categories, Down / Up move in the list,
//! Enter / Space open and pick, Esc closes.

use crate::bank;
use crate::card_match::Tab;
use crate::deposits;
use crate::kit::{self, Command, Icon, t};
use crate::theme::{self as th, is_rtl};
use std::ops::Range;

use gpui::{
    Anchor, Context, Div, EventEmitter, FocusHandle, FontWeight, Window, anchored, deferred, div,
    prelude::*, px,
};

/// Where a command leads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Home,
    /// The list of all businesses.
    Launcher,
    Customers,
    Journal,
    Documents,
    /// The new-document form on this document kind.
    NewDocument(usize),
    Receipts,
    Donations,
    Expenses,
    SupplierPayment,
    /// The card matching page on this view.
    CardMatch(Tab),
    /// The bank page on this tab.
    Bank(bank::Tab),
    /// The reports page on this report.
    Report(&'static str),
    /// The sales page on this view.
    Sales(&'static str),
    Settings,
    Ledger,
    /// The deposits page on this tab.
    Deposits(deposits::Tab),
    Import,
    Backup,
    /// The backup page, asking for the folder of the export.
    ForeignExport,
}

impl EventEmitter<Target> for Menubar {}

/// The categories and their commands, in the order of the owner's screenshots.
const MENUS: [(&str, &[&str]); 6] = [
    (
        "הנהלת חשבונות",
        &[
            "כרטיסי חשבון - מפורט / אינדקס חשבונות",
            "כרטיסי חשבון - מרוכז",
            "קליטה/עדכון פקודות יומן",
            "קליטת חשבוניות הוצאה/הכנסה",
            "קליטת תשלום לספק",
            "דוח שיקים",
            "דוח מסמכים שניקלטו",
            "דוח פ.יומן מסמכים שנקלטו",
            "קליטת רשימון יבוא",
            "קליטת חשבונית עצמית",
            "הגדרה/עדכון חיוב תקופתי קבוע - ריטיינר",
            "הפקת חיוב תקופתי קבוע - ריטיינר",
            "קליטת שערי מט\"ח",
            "איתור תנועות הנהלת חשבונות",
            "דוח התאמות כרטיסים",
            "ביטול התאמות בכרטיסים",
            "התאמת בנקים",
            "קליטה/עדכון דפי בנק",
            "איתור תנועות בדוח מתאימים",
            "דוח התאמות בנק",
            "ביטול התאמות בנק",
            "רשימת עסקים",
        ],
    ),
    (
        "מסמכים",
        &[
            "חשבונית מס",
            "חשבונית מס קבלה",
            "חשבונית מס זיכוי",
            "תעודת משלוח",
            "תעודת החזרה",
            "הצעת מחיר",
            "הזמנה",
            "חשבון חיוב",
            "מסמכים נוספים...",
            "הפקת מסמכים מרוכזת",
            "העתקת מסמכים",
            "דוח מסמכים",
            "דוח רווח למסמכים",
            "דוח רווח לפי לקוחות",
            "דוח מכירות לפי חודשים",
            "מסמכים פתוחים",
            "מסמכים לתשלום",
            "גיול חובות לפי חודשים",
            "סגירת מסמכים ידנית",
            "ביטול סגירת מסמכים",
            "ביטול מסמכים",
            "הגדרת סוג מסמכים",
            "עדכון הערה למסמכים",
        ],
    ),
    (
        "קופה",
        &[
            "קבלות",
            "הפקדות",
            "ספר קופה",
            "איתור תנועות בספר קופה",
            "תיקון פרטי תנועות בקופה",
            "תיקון תאריכי פרעון",
            "העתקת קבלות",
            "העתקת הפקדות",
            "הפקת חשבונית מתשלום דחוי",
            "ביטול קבלות",
            "ביטול הפקדות",
            "דוח קבלות",
            "דוח הפקדות",
            "ריכוז תרומות",
            "הגדרות קופה",
        ],
    ),
    (
        "דוחות",
        &[
            "דוח מע\"מ",
            "דוח מקדמות",
            "כרטסת הנהלת חשבונות",
            "מאזן בוחן",
            "טיוטת דוחות כספיים",
            "דוח מכירות לתקופה",
            "דוח קניות לתקופה",
            "דוח סכומים לגביה",
            "קליטת תקציב",
            "דוח תקציב",
            "דוח תקציב השוואתי",
            "דוח תקציב לפי חודשים",
            "ניכוי מס במקור מלקוחות",
            "ניכוי מס במקור מספקים",
            "מערכת 1000",
            "דוח אינדקס קודי מיון",
            "דוח אינדקס כרטיסי חשבון",
            "דוח רציפות אסמכתאות",
            "דוח חישוב ריבית",
            "דוח פקודות בטיוטא",
            "דוח מכירות לפי חודשים",
            "דוח מסמכים",
            "דוח קבלות",
            "דוח הפקדות",
            "דוח שיקים",
            "העתקת מסמכים",
            "מסמכים פתוחים",
        ],
    ),
    (
        "הגדרות",
        &[
            "קודי מיון / סוגי תנועה",
            "קודי מע\"מ",
            "קודי מט\"ח",
            "קודי סטטוס עסק",
            "קודי סוג כרטיס",
            "קבוצות לדוחות הכספיים",
            "סעיפים לדוחות הכספיים",
            "סווגי מאזן / כותרות אינדקס חשבונות",
            "חשבונות בנק",
            "פרוייקטים",
            "סוגי מסמכים",
            "סוגי קבלה",
            "סוגי הפקדה",
            "קודי בנק",
            "סוגי תקבול",
            "הגדרת מספרי שיקים",
            "הגדרות הדפסה וסריקה",
            "דוא\"ל וחתימה דיגיטלית",
            "חשבוניות ישראל - הזדהות",
            "חשבוניות ישראל - איפוס",
            "פרטי עסק",
        ],
    ),
    (
        "תחזוקה",
        &[
            "גיבוי נתונים",
            "יצוא נתונים לתוכנה זרה",
            "יבוא נתונים מתוכנה זרה",
            "יצוא נתונים למחשב אחר",
            "יבוא נתונים ממחשב אחר",
            "בחירת מדפסת",
            "העברת נתוני כרטיסים",
            "העברת נתוני פריטים",
            "יבוא כרטיסי חשבון מקובץ טקסט",
            "יבוא כרטיסי פריטים מקובץ טקסט",
            "יבוא מסמכים/קבלות מתוכנה זרה",
            "תוכניות שרות",
            "העברת שנה",
            "עיצוב ממשק משתמש",
        ],
    ),
];

const ICONS: [Icon; 6] = [
    Icon::Book,
    Icon::Document,
    Icon::Wallet,
    Icon::Chart,
    Icon::Sliders,
    Icon::Wrench,
];

/// The screen a command opens, if it is built.
fn target(category: &str, command: &str) -> Option<Target> {
    Some(match (category, command) {
        ("הנהלת חשבונות", "כרטיסי חשבון - מפורט / אינדקס חשבונות") => {
            Target::Customers
        }
        ("הנהלת חשבונות", "קליטה/עדכון פקודות יומן") => {
            Target::Journal
        }
        ("הנהלת חשבונות", "קליטת חשבוניות הוצאה/הכנסה") => {
            Target::Expenses
        }
        ("הנהלת חשבונות", "קליטת תשלום לספק") => Target::SupplierPayment,
        ("הנהלת חשבונות", "דוח התאמות כרטיסים") => {
            Target::CardMatch(Tab::Report)
        }
        ("הנהלת חשבונות", "ביטול התאמות בכרטיסים") => {
            Target::CardMatch(Tab::Matched)
        }
        ("הנהלת חשבונות", "התאמת בנקים" | "קליטה/עדכון דפי בנק") => {
            Target::Bank(bank::Tab::Statement)
        }
        ("הנהלת חשבונות", "איתור תנועות בדוח מתאימים" | "דוח התאמות בנק") => {
            Target::Bank(bank::Tab::Report)
        }
        ("הנהלת חשבונות", "ביטול התאמות בנק") => {
            Target::Bank(bank::Tab::Matched)
        }
        ("הנהלת חשבונות", "רשימת עסקים") => Target::Launcher,
        ("מסמכים", "חשבונית מס") => Target::NewDocument(0),
        ("מסמכים", "חשבונית מס קבלה") => Target::NewDocument(1),
        ("מסמכים" | "דוחות", "דוח מסמכים") => Target::Documents,
        ("מסמכים" | "דוחות", "דוח מכירות לפי חודשים") => {
            Target::Sales("month")
        }
        ("מסמכים", "גיול חובות לפי חודשים") => Target::Report("aging"),
        ("קופה", "קבלות") | ("קופה" | "דוחות", "דוח קבלות") => {
            Target::Receipts
        }
        ("קופה", "ריכוז תרומות") => Target::Donations,
        ("קופה", "הפקדות") => Target::Deposits(deposits::Tab::New),
        ("קופה", "העתקת הפקדות" | "ביטול הפקדות") | ("קופה" | "דוחות", "דוח הפקדות") => {
            Target::Deposits(deposits::Tab::Report)
        }
        ("הנהלת חשבונות" | "דוחות", "דוח שיקים") | (_, "תיקון תאריכי פרעון") => {
            Target::Deposits(deposits::Tab::Cheques)
        }
        ("דוחות", "דוח מע\"מ") => Target::Report("vat"),
        ("דוחות", "מאזן בוחן") => Target::Report("trial-balance"),
        ("דוחות", "כרטסת הנהלת חשבונות") => Target::Ledger,
        ("הגדרות", "פרטי עסק") => Target::Settings,
        // A backup file is also what moves a business to another computer.
        ("תחזוקה", "גיבוי נתונים" | "יצוא נתונים למחשב אחר") => {
            Target::Backup
        }
        ("תחזוקה", "יצוא נתונים לתוכנה זרה") => Target::ForeignExport,
        ("תחזוקה", "יבוא נתונים מתוכנה זרה") => Target::Import,
        _ => return None,
    })
}

/// The rows of each category that open a new group, under a rule.
const GROUPS: [&[usize]; 6] = [
    &[2, 5, 8, 13, 16, 21],
    &[9, 11, 18, 21],
    &[3, 6, 9, 11, 14],
    &[2, 5, 8, 12, 15, 20],
    &[8, 13, 18, 20],
    &[5, 6, 12],
];

/// The key that opens `target` from anywhere. A particular report or view has none: the reports
/// shortcut opens whichever was chosen last.
fn hint(target: Target) -> Option<String> {
    kit::shortcut_hint(match target {
        Target::Launcher => Command::Businesses,
        Target::Customers => Command::Customers,
        Target::Journal => Command::Journal,
        Target::Documents => Command::Documents,
        Target::NewDocument(0) => Command::Invoice,
        Target::NewDocument(1) => Command::InvoiceReceipt,
        Target::Receipts => Command::Receipts,
        Target::Expenses => Command::Expenses,
        Target::Bank(bank::Tab::Statement) => Command::Bank,
        Target::Settings => Command::Settings,
        Target::Ledger => Command::Ledger,
        Target::Deposits(deposits::Tab::New) => Command::Deposits,
        _ => return None,
    })
}

/// The rows of category `c` as columns no taller than `room`, as few as will do.
fn columns(c: usize, room: f32) -> Vec<Range<usize>> {
    let len = MENUS[c].1.len();
    let height = |rows: &Range<usize>| {
        // A rule at the top of a column is not drawn.
        let rules = GROUPS[c]
            .iter()
            .filter(|&&at| at > rows.start && at < rows.end);
        rows.len() as f32 * ROW_H + rules.count() as f32 * RULE_H
    };
    let split = |n: usize| -> Vec<Range<usize>> {
        let per = len.div_ceil(n);
        (0..len)
            .step_by(per)
            .map(|at| at..(at + per).min(len))
            .collect()
    };
    (1..len)
        .map(split)
        .find(|columns| columns.iter().all(|rows| height(rows) <= room))
        .unwrap_or_else(|| split(len))
}

/// The rows of category `c` that can be picked.
fn built(c: usize) -> Vec<usize> {
    let (name, commands) = MENUS[c];
    (0..commands.len())
        .filter(|&i| target(name, commands[i]).is_some())
        .collect()
}

const ROW_H: f32 = 28.;
/// A rule between two groups, with the room around it.
const RULE_H: f32 = 1. + 2. * th::S_8;
/// Room above and around a drop-down that its rows cannot use.
const CHROME_H: f32 = 116.;

pub struct Menubar {
    /// The open category and its highlighted row.
    open: Option<(usize, Option<usize>)>,
    handles: Vec<FocusHandle>,
    /// Whether the keyboard put the highlight of the open menu where it is.
    keyed: bool,
    /// The screen under the bar: its command is checked.
    here: Option<Target>,
}

impl Menubar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let handles = MENUS
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        Menubar {
            open: None,
            handles,
            keyed: false,
            here: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    fn open(&mut self, c: usize, cx: &mut Context<Self>) {
        kit::close_menu();
        self.open = Some((c, built(c).first().copied()));
        cx.notify();
    }

    fn pick(&mut self, target: Target, cx: &mut Context<Self>) {
        self.close(cx);
        cx.emit(target);
    }

    fn key(&mut self, c: usize, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = MENUS.len();
        let onward = if is_rtl() { "left" } else { "right" };
        match key {
            "left" | "right" => {
                let to = if key == onward { c + 1 } else { c + n - 1 } % n;
                window.focus(&self.handles[to], cx);
                if self.open.is_some() {
                    self.open(to, cx);
                }
            }
            "up" | "down" => {
                self.keyed = true;
                match self.open {
                    Some((open, hot)) if open == c => {
                        let rows = built(c);
                        if rows.is_empty() {
                            return;
                        }
                        let at = hot.and_then(|h| rows.iter().position(|&r| r == h));
                        let step = if key == "down" { 1 } else { rows.len() - 1 };
                        let to = at.map_or(0, |a| (a + step) % rows.len());
                        self.open = Some((c, Some(rows[to])));
                        cx.notify();
                    }
                    _ => self.open(c, cx),
                }
            }
            "escape" if self.open.is_some() => self.close(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The Enter / Space of a focused category, or a mouse click on it.
    fn click(&mut self, c: usize, keyboard: bool, cx: &mut Context<Self>) {
        self.keyed = keyboard;
        match self.open {
            Some((open, hot)) if open == c => match hot.filter(|_| keyboard) {
                Some(row) => {
                    let (name, commands) = MENUS[c];
                    if let Some(to) = target(name, commands[row]) {
                        self.pick(to, cx);
                    }
                }
                None => self.close(cx),
            },
            _ => self.open(c, cx),
        }
    }

    fn category(
        &self,
        c: usize,
        current: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (name, _) = MENUS[c];
        let open = self.open.is_some_and(|(o, _)| o == c);
        let dimmed = built(c).is_empty();
        let handle = self.handles[c].clone();
        // The card with the underline marks the open menu, or else the page's category.
        let active = match self.open {
            Some(_) => open,
            None => current == Some(c),
        };
        // A narrow window trades padding for keeping the row on one line.
        let pad = if f32::from(window.viewport_size().width) < 960. {
            px(6.)
        } else {
            px(10.)
        };
        let color = if dimmed { th::subtle() } else { th::ink() };
        let underline = div()
            .absolute()
            .bottom(px(1.))
            .left(gpui::relative(0.35))
            .right(gpui::relative(0.35))
            .h(px(3.))
            .rounded(px(2.))
            .bg(th::signal());
        let button = kit::ring_border(kit::row().id(("category", c)))
            .track_focus(&handle)
            .focus_visible(kit::ring)
            .relative()
            .h(px(34.))
            .px(pad)
            .gap(px(7.))
            .items_center()
            .rounded(px(th::R_CTL))
            .whitespace_nowrap()
            .cursor_pointer()
            .text_color(color)
            .when(active, |d| {
                d.bg(th::surface()).shadow(th::lift()).child(underline)
            })
            .map(|d| {
                if active {
                    d.hover(kit::hover_card).active(kit::press_box)
                } else {
                    d.hover(kit::hover_tab).active(kit::press_tab)
                }
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    window.focus(&this.handles[c], cx);
                    this.click(c, event.is_keyboard(), cx);
                }),
            )
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    this.key(c, event.keystroke.key.as_str(), window, cx);
                }),
            )
            // Tab leaves the menu behind.
            .on_action(cx.listener(|this, _: &kit::FocusNext, _, cx| {
                this.close(cx);
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &kit::FocusPrev, _, cx| {
                this.close(cx);
                cx.propagate();
            }))
            .child(kit::icon(ICONS[c], 18., color))
            .child(t(name));
        let list = open.then(|| {
            let (corner, hang) = match is_rtl() {
                true => (Anchor::TopRight, div().right(px(0.))),
                false => (Anchor::TopLeft, div().left(px(0.))),
            };
            hang.absolute().top(px(38.)).child(
                deferred(
                    anchored()
                        .anchor(corner)
                        .snap_to_window_with_margin(px(8.))
                        .child(self.list(c, window, cx)),
                )
                .with_priority(1),
            )
        });
        div().relative().flex_none().child(button).children(list)
    }

    /// The drop-down of category `c`, in as many columns as the window's height asks for.
    fn list(&self, c: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (name, commands) = MENUS[c];
        let hot = self.open.and_then(|(_, hot)| hot);
        let room = f32::from(window.viewport_size().height) - CHROME_H;
        let here = self.here;
        let any_checked = built(c)
            .into_iter()
            .any(|i| target(name, commands[i]) == here);
        let row = |i: usize| {
            let command = commands[i];
            let to = target(name, command);
            let checked = to.is_some() && to == here;
            let base = kit::ring_border(kit::row().id(("command", i)))
                .h(px(ROW_H))
                .w_full()
                .px(px(th::S_12))
                .gap(px(th::S_24))
                .items_center()
                .justify_between()
                .rounded(px(th::R_CTL))
                .whitespace_nowrap();
            let mark = any_checked.then(|| {
                let slot = div().size(px(16.)).flex_none();
                slot.when(checked, |d| {
                    d.child(kit::icon(Icon::Check, 16., th::signal()))
                })
            });
            let label = kit::row()
                .items_center()
                .gap(px(th::S_8))
                .children(mark)
                .child(
                    div()
                        .when(checked, |d| d.font_weight(FontWeight::BOLD))
                        .child(t(command)),
                );
            match to {
                Some(to) => base
                    .cursor_pointer()
                    .when(hot == Some(i), kit::hover_item)
                    .map(|d| {
                        if hot == Some(i) && self.keyed {
                            kit::ring(d)
                        } else {
                            d.hover(kit::hover_item).active(kit::press_item)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(to, cx)))
                    .child(label)
                    .children(hint(to).map(|key| kit::small(kit::ltr(key)))),
                None => base
                    .text_color(th::subtle())
                    .child(label)
                    .child(kit::small(t("בקרוב"))),
            }
        };
        let rule = || {
            div()
                .h(px(1.))
                .my(px(th::S_8))
                .mx(px(th::S_12))
                .bg(th::line())
        };
        let mut sheet = kit::row().items_start().gap(px(th::S_8));
        for rows in columns(c, room) {
            let mut column = div().flex().flex_col().min_w(px(200.));
            for i in rows.clone() {
                if i > rows.start && GROUPS[c].contains(&i) {
                    column = column.child(rule());
                }
                column = column.child(row(i));
            }
            sheet = sheet.child(column);
        }
        let version = (c == MENUS.len() - 1).then(|| {
            let line = format!("גרסה {}", kit::ltr(env!("CARGO_PKG_VERSION")));
            kit::fill(kit::small(t(&line))).px(px(th::S_12)).py(px(6.))
        });
        let frame = div()
            .id("menubar-list")
            .occlude()
            .p(px(th::S_8))
            .rounded(px(th::R_POP))
            .bg(th::overlay())
            .border_1()
            .border_color(th::divider())
            .shadow(th::float())
            .text_color(th::ink())
            .child(sheet)
            .children(version);
        // Each category fades in anew.
        kit::enter_menu(("menubar-list", c), frame)
    }

    /// The bar for the business called `business`; `current` is the category of the open page and
    /// `here` the command that leads to it.
    pub fn view(
        &mut self,
        business: &str,
        current: Option<usize>,
        here: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.here = here;
        // The business name leads home.
        let home = kit::tabbable(kit::ring_border(div().id("home")))
            .flex_none()
            .h(px(34.))
            .px(px(th::S_4))
            .flex()
            .items_center()
            .rounded(px(th::R_CTL))
            .whitespace_nowrap()
            .cursor_pointer()
            .text_size(px(th::FS_16))
            .font_weight(FontWeight::BOLD)
            .hover(kit::hover_link)
            .active(kit::press_link)
            .on_click(cx.listener(|this, _, _, cx| this.pick(Target::Home, cx)))
            .child(div().max_w(px(180.)).truncate().child(t(business)));
        let divider = div()
            .flex_none()
            .w(px(1.))
            .h(px(22.))
            .mx(px(th::S_8))
            .bg(th::divider());
        // Behind the categories and over everything else in the bar: a press that closes a menu
        // does nothing more.
        let veil = self.open.is_some().then(|| {
            div()
                .id("menubar-veil")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close(cx)),
                )
        });
        let categories = (0..MENUS.len()).map(|c| self.category(c, current, window, cx));
        let categories = kit::row()
            .flex_1()
            .min_w(px(0.))
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .children(categories);
        kit::row()
            .relative()
            .w_full()
            .flex_none()
            .min_h(px(th::BAR_H))
            .items_center()
            .px(px(th::S_16))
            .border_b_1()
            .border_color(th::line())
            .child(home)
            .child(divider)
            .children(veil)
            .child(categories)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_is_reachable_from_the_bar() {
        let targets: Vec<Target> = MENUS
            .iter()
            .flat_map(|(name, commands)| commands.iter().filter_map(|c| target(name, c)))
            .collect();
        for wanted in [
            Target::Launcher,
            Target::Customers,
            Target::Journal,
            Target::Documents,
            Target::NewDocument(0),
            Target::NewDocument(1),
            Target::Receipts,
            Target::Expenses,
            Target::SupplierPayment,
            Target::CardMatch(Tab::Report),
            Target::CardMatch(Tab::Matched),
            Target::Bank(bank::Tab::Statement),
            Target::Bank(bank::Tab::Matched),
            Target::Bank(bank::Tab::Report),
            Target::Report("trial-balance"),
            Target::Report("vat"),
            Target::Report("aging"),
            Target::Ledger,
            Target::Deposits(deposits::Tab::New),
            Target::Deposits(deposits::Tab::Cheques),
            Target::Deposits(deposits::Tab::Report),
            Target::Sales("month"),
            Target::Settings,
            Target::Backup,
            Target::ForeignExport,
        ] {
            assert!(targets.contains(&wanted), "{wanted:?}");
        }
    }

    #[test]
    fn groups_and_columns_cover_every_row() {
        for (c, (_, commands)) in MENUS.iter().enumerate() {
            assert!(GROUPS[c].is_sorted() && GROUPS[c].iter().all(|&at| at < commands.len()));
            for room in [100., 480., 2000.] {
                let rows: Vec<usize> = columns(c, room).into_iter().flatten().collect();
                assert_eq!(rows, (0..commands.len()).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn a_hint_is_the_shortcut_that_opens_the_row() {
        assert_eq!(hint(Target::NewDocument(0)).as_deref(), Some("F2"));
        assert_eq!(hint(Target::Journal).as_deref(), Some("Ctrl+1"));
        assert_eq!(hint(Target::Report("vat")), None);
    }

    #[test]
    fn the_bar_matches_the_owners_screenshots() {
        let expected: [(&str, &[&str]); 6] = [
            (
                "הנהלת חשבונות",
                &[
                    "כרטיסי חשבון - מפורט / אינדקס חשבונות",
                    "כרטיסי חשבון - מרוכז",
                    "קליטה/עדכון פקודות יומן",
                    "קליטת חשבוניות הוצאה/הכנסה",
                    "קליטת תשלום לספק",
                    "דוח שיקים",
                    "דוח מסמכים שניקלטו",
                    "דוח פ.יומן מסמכים שנקלטו",
                    "קליטת רשימון יבוא",
                    "קליטת חשבונית עצמית",
                    "הגדרה/עדכון חיוב תקופתי קבוע - ריטיינר",
                    "הפקת חיוב תקופתי קבוע - ריטיינר",
                    "קליטת שערי מט\"ח",
                    "איתור תנועות הנהלת חשבונות",
                    "דוח התאמות כרטיסים",
                    "ביטול התאמות בכרטיסים",
                    "התאמת בנקים",
                    "קליטה/עדכון דפי בנק",
                    "איתור תנועות בדוח מתאימים",
                    "דוח התאמות בנק",
                    "ביטול התאמות בנק",
                    "רשימת עסקים",
                ],
            ),
            (
                "מסמכים",
                &[
                    "חשבונית מס",
                    "חשבונית מס קבלה",
                    "חשבונית מס זיכוי",
                    "תעודת משלוח",
                    "תעודת החזרה",
                    "הצעת מחיר",
                    "הזמנה",
                    "חשבון חיוב",
                    "מסמכים נוספים...",
                    "הפקת מסמכים מרוכזת",
                    "העתקת מסמכים",
                    "דוח מסמכים",
                    "דוח רווח למסמכים",
                    "דוח רווח לפי לקוחות",
                    "דוח מכירות לפי חודשים",
                    "מסמכים פתוחים",
                    "מסמכים לתשלום",
                    "גיול חובות לפי חודשים",
                    "סגירת מסמכים ידנית",
                    "ביטול סגירת מסמכים",
                    "ביטול מסמכים",
                    "הגדרת סוג מסמכים",
                    "עדכון הערה למסמכים",
                ],
            ),
            (
                "קופה",
                &[
                    "קבלות",
                    "הפקדות",
                    "ספר קופה",
                    "איתור תנועות בספר קופה",
                    "תיקון פרטי תנועות בקופה",
                    "תיקון תאריכי פרעון",
                    "העתקת קבלות",
                    "העתקת הפקדות",
                    "הפקת חשבונית מתשלום דחוי",
                    "ביטול קבלות",
                    "ביטול הפקדות",
                    "דוח קבלות",
                    "דוח הפקדות",
                    "ריכוז תרומות",
                    "הגדרות קופה",
                ],
            ),
            (
                "דוחות",
                &[
                    "דוח מע\"מ",
                    "דוח מקדמות",
                    "כרטסת הנהלת חשבונות",
                    "מאזן בוחן",
                    "טיוטת דוחות כספיים",
                    "דוח מכירות לתקופה",
                    "דוח קניות לתקופה",
                    "דוח סכומים לגביה",
                    "קליטת תקציב",
                    "דוח תקציב",
                    "דוח תקציב השוואתי",
                    "דוח תקציב לפי חודשים",
                    "ניכוי מס במקור מלקוחות",
                    "ניכוי מס במקור מספקים",
                    "מערכת 1000",
                    "דוח אינדקס קודי מיון",
                    "דוח אינדקס כרטיסי חשבון",
                    "דוח רציפות אסמכתאות",
                    "דוח חישוב ריבית",
                    "דוח פקודות בטיוטא",
                    "דוח מכירות לפי חודשים",
                    "דוח מסמכים",
                    "דוח קבלות",
                    "דוח הפקדות",
                    "דוח שיקים",
                    "העתקת מסמכים",
                    "מסמכים פתוחים",
                ],
            ),
            (
                "הגדרות",
                &[
                    "קודי מיון / סוגי תנועה",
                    "קודי מע\"מ",
                    "קודי מט\"ח",
                    "קודי סטטוס עסק",
                    "קודי סוג כרטיס",
                    "קבוצות לדוחות הכספיים",
                    "סעיפים לדוחות הכספיים",
                    "סווגי מאזן / כותרות אינדקס חשבונות",
                    "חשבונות בנק",
                    "פרוייקטים",
                    "סוגי מסמכים",
                    "סוגי קבלה",
                    "סוגי הפקדה",
                    "קודי בנק",
                    "סוגי תקבול",
                    "הגדרת מספרי שיקים",
                    "הגדרות הדפסה וסריקה",
                    "דוא\"ל וחתימה דיגיטלית",
                    "חשבוניות ישראל - הזדהות",
                    "חשבוניות ישראל - איפוס",
                    "פרטי עסק",
                ],
            ),
            (
                "תחזוקה",
                &[
                    "גיבוי נתונים",
                    "יצוא נתונים לתוכנה זרה",
                    "יבוא נתונים מתוכנה זרה",
                    "יצוא נתונים למחשב אחר",
                    "יבוא נתונים ממחשב אחר",
                    "בחירת מדפסת",
                    "העברת נתוני כרטיסים",
                    "העברת נתוני פריטים",
                    "יבוא כרטיסי חשבון מקובץ טקסט",
                    "יבוא כרטיסי פריטים מקובץ טקסט",
                    "יבוא מסמכים/קבלות מתוכנה זרה",
                    "תוכניות שרות",
                    "העברת שנה",
                    "עיצוב ממשק משתמש",
                ],
            ),
        ];
        assert_eq!(MENUS, expected);
    }
}
