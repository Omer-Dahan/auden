//! The bar across the top of a business's workspace: the business name on the start side, a divider
//! and the command categories beside it, each opening a drop-down of its commands. Commands
//! without a screen yet are listed dimmed.
//!
//! Keyboard, on a category: Left / Right move between categories, Down / Up move in the list,
//! Enter / Space open and pick, Esc closes.

use crate::card_match::Tab;
use crate::kit::{self, Icon, t};
use crate::theme::{self as th, is_rtl};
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
    /// The reports page on this report.
    Report(&'static str),
    /// The sales page on this view.
    Sales(&'static str),
    Settings,
    Import,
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
        ("דוחות", "דוח מע\"מ") => Target::Report("vat"),
        ("דוחות", "מאזן בוחן") => Target::Report("trial-balance"),
        ("הגדרות", "פרטי עסק") => Target::Settings,
        ("תחזוקה", "יבוא נתונים מתוכנה זרה") => Target::Import,
        _ => return None,
    })
}

/// The rows of category `c` that can be picked.
fn built(c: usize) -> Vec<usize> {
    let (name, commands) = MENUS[c];
    (0..commands.len())
        .filter(|&i| target(name, commands[i]).is_some())
        .collect()
}

const ROW_H: f32 = 28.;
/// Room above and around a drop-down that its rows cannot use.
const CHROME_H: f32 = 108.;

pub struct Menubar {
    /// The open category and its highlighted row.
    open: Option<(usize, Option<usize>)>,
    handles: Vec<FocusHandle>,
    /// Whether the keyboard put the highlight of the open menu where it is.
    keyed: bool,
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
        let fits = ((room / ROW_H) as usize).max(1);
        let per_column = commands.len().div_ceil(commands.len().div_ceil(fits));
        let mut rows = Vec::with_capacity(commands.len());
        for (i, &command) in commands.iter().enumerate() {
            let base = kit::ring_border(kit::row().id(("command", i)))
                .h(px(ROW_H))
                .w_full()
                .px(px(th::S_12))
                .gap(px(th::S_16))
                .items_center()
                .justify_between()
                .rounded(px(th::R_CTL))
                .whitespace_nowrap();
            let label = div().child(t(command));
            let row = match target(name, command) {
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
                    .child(label),
                None => base
                    .text_color(th::subtle())
                    .child(label)
                    .child(kit::small(t("בקרוב"))),
            };
            rows.push(row.into_any_element());
        }
        let mut columns = kit::row().items_start().gap(px(th::S_8));
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            let column = div()
                .flex()
                .flex_col()
                .min_w(px(200.))
                .children(rows.by_ref().take(per_column));
            columns = columns.child(column);
        }
        let version = (c == MENUS.len() - 1).then(|| {
            let line = format!("גרסה {}", kit::ltr(env!("CARGO_PKG_VERSION")));
            kit::fill(kit::small(t(&line))).px(px(th::S_12)).py(px(6.))
        });
        div()
            .id("menubar-list")
            .occlude()
            .p(px(th::S_4))
            .rounded(px(th::R_POP))
            .bg(th::overlay())
            .border_1()
            .border_color(th::line())
            .shadow(th::float())
            .text_color(th::ink())
            .child(columns)
            .children(version)
    }

    /// The bar for the business called `business`; `current` is the category of the open page.
    pub fn view(
        &mut self,
        business: &str,
        current: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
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
            Target::Report("trial-balance"),
            Target::Report("vat"),
            Target::Report("aging"),
            Target::Sales("month"),
            Target::Settings,
        ] {
            assert!(targets.contains(&wanted), "{wanted:?}");
        }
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
