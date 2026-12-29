//! The bar across the top of a business's workspace: the breadcrumb on the start side and the
//! command categories in one centered row, each opening a drop-down of its commands. Commands
//! without a screen yet are listed dimmed.
//!
//! Keyboard, on a category: Left / Right move between categories, Down / Up move in the list,
//! Enter / Space open and pick, Esc closes.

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
    Documents,
    /// The new-document form on this document kind.
    NewDocument(usize),
    Receipts,
    Expenses,
    /// The reports page on this report.
    Report(&'static str),
    /// The sales page on this view.
    Sales(&'static str),
    Settings,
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
            "הדפסת שיקים / דוח תשלום לספקים",
            "קליטת תשלום לספק",
            "ביטול שיקים",
            "דוח שיקים",
            "פקודות יומן אוטומטיות מ-DOCS",
            "דוח מסמכים שניקלטו",
            "דוח פ.יומן מסמכים שנקלטו",
            "קליטת רשימון יבוא",
            "קליטת חשבונית עצמית",
            "קליטת ניכוי ביטוח לאומי במקור",
            "הגדרה/עדכון חיוב תקופתי קבוע - ריטיינר",
            "הפקת חיוב תקופתי קבוע - ריטיינר",
            "קליטת שערי מט\"ח",
            "איתור תנועות הנהלת חשבונות",
            "התאמת כרטיסים",
            "דוח התאמות כרטיסים",
            "ביטול התאמות בכרטיסים",
            "התאמת בנקים",
            "קליטה/עדכון דפי בנק",
            "איתור תנועות בדוח מתאימים",
            "דוח התאמות בנק",
            "ביטול התאמות בנק",
            "רשימת עסקים",
            "רשיון שימוש",
            "אישור רישום מס הכנסה",
            "יציאה",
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
            "חשבונית-קליטה מפנקס",
            "מסמכים נוספים...",
            "הפקת מסמכים מרוכזת",
            "קובץ רשות שיווק",
            "דוח בולים",
            "קוד הפעלה רשות שיווק",
            "העתקת מסמכים",
            "דוח מסמכים",
            "דוח רווח למסמכים",
            "דוח רווח לפי פריטים",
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
            "דוח תורים מוזמנים",
            "דוח מכירות לתקופה",
            "דוח קניות לתקופה",
            "דוח סכומים לגביה",
            "דוחות קופות רשומות",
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
            "הקמה/עדכון קופות רשומות",
            "הקמה/עדכון מבצעים לקופות רשומות",
            "הקמה/עדכון מועדונים",
            "קוד הפעלה קופות רשומות",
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
            "אתר אודן",
            "עיצוב ממשק משתמש",
            "מחשבון",
            "שחרור משתמשים",
        ],
    ),
];

/// The screen a command opens, if it is built.
fn target(category: &str, command: &str) -> Option<Target> {
    Some(match (category, command) {
        ("הנהלת חשבונות", "כרטיסי חשבון - מפורט / אינדקס חשבונות") => {
            Target::Customers
        }
        ("הנהלת חשבונות", "קליטת חשבוניות הוצאה/הכנסה") => {
            Target::Expenses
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
        ("דוחות", "דוח מע\"מ") => Target::Report("vat"),
        ("דוחות", "מאזן בוחן") => Target::Report("trial-balance"),
        ("הגדרות", "פרטי עסק") => Target::Settings,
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
            "up" | "down" => match self.open {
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
            },
            "escape" if self.open.is_some() => self.close(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The Enter / Space of a focused category, or a mouse click on it.
    fn click(&mut self, c: usize, keyboard: bool, cx: &mut Context<Self>) {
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (name, _) = MENUS[c];
        let open = self.open.is_some_and(|(o, _)| o == c);
        let dimmed = built(c).is_empty();
        let handle = self.handles[c].clone();
        // A narrow window trades padding for keeping the row on one line.
        let pad = if f32::from(window.viewport_size().width) < 960. {
            px(3.5)
        } else {
            px(5.)
        };
        let button = kit::ring_border(div().id(("category", c)))
            .track_focus(&handle)
            .focus_visible(kit::ring)
            .h(px(32.))
            .px(pad)
            .flex()
            .items_center()
            .rounded(px(th::R_CTL))
            .whitespace_nowrap()
            .cursor_pointer()
            .text_color(if dimmed { th::subtle() } else { th::ink() })
            .when(open, |d| d.bg(th::wash_strong()))
            .hover(|s| s.bg(th::wash_strong()))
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
            .child(t(name));
        let list = open.then(|| {
            let (corner, hang) = match is_rtl() {
                true => (Anchor::TopRight, div().right(px(0.))),
                false => (Anchor::TopLeft, div().left(px(0.))),
            };
            hang.absolute().top(px(36.)).child(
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
            let base = kit::row()
                .id(("command", i))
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
                    .when(hot == Some(i), |d| d.bg(th::wash_strong()))
                    .hover(|s| s.bg(th::wash_strong()))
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
            .border_color(th::line_strong())
            .shadow_lg()
            .text_color(th::ink())
            .child(columns)
            .children(version)
    }

    /// The bar for the business called `business`.
    pub fn view(&mut self, business: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let crumb = |id: &'static str| {
            kit::tabbable(kit::ring_border(div().id(id)))
                .h(px(32.))
                .px(px(5.))
                .flex()
                .items_center()
                .rounded(px(th::R_CTL))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(th::wash_strong()))
        };
        let all = crumb("all-businesses")
            .text_color(th::muted())
            .on_click(cx.listener(|this, _, _, cx| this.pick(Target::Launcher, cx)))
            .child(t("כל העוסקים"));
        let home = crumb("home")
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, _, cx| this.pick(Target::Home, cx)))
            .child(div().max_w(px(140.)).truncate().child(t(business)));
        let breadcrumb = kit::row()
            .flex_none()
            .h(px(32.))
            .items_center()
            .child(all)
            .child(kit::icon(Icon::Chevron, 12., th::subtle()))
            .child(home);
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
        let categories = (0..MENUS.len()).map(|c| self.category(c, window, cx));
        let categories = kit::row()
            .flex_1()
            .min_w(px(0.))
            .flex_wrap()
            .justify_center()
            .gap_y(px(th::S_4))
            .children(categories);
        kit::row()
            .relative()
            .w_full()
            .flex_none()
            .items_start()
            .gap(px(th::S_8))
            .px(px(th::S_8))
            .py(px(6.))
            .child(breadcrumb)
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
            Target::Documents,
            Target::NewDocument(0),
            Target::NewDocument(1),
            Target::Receipts,
            Target::Expenses,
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
                    "הדפסת שיקים / דוח תשלום לספקים",
                    "קליטת תשלום לספק",
                    "ביטול שיקים",
                    "דוח שיקים",
                    "פקודות יומן אוטומטיות מ-DOCS",
                    "דוח מסמכים שניקלטו",
                    "דוח פ.יומן מסמכים שנקלטו",
                    "קליטת רשימון יבוא",
                    "קליטת חשבונית עצמית",
                    "קליטת ניכוי ביטוח לאומי במקור",
                    "הגדרה/עדכון חיוב תקופתי קבוע - ריטיינר",
                    "הפקת חיוב תקופתי קבוע - ריטיינר",
                    "קליטת שערי מט\"ח",
                    "איתור תנועות הנהלת חשבונות",
                    "התאמת כרטיסים",
                    "דוח התאמות כרטיסים",
                    "ביטול התאמות בכרטיסים",
                    "התאמת בנקים",
                    "קליטה/עדכון דפי בנק",
                    "איתור תנועות בדוח מתאימים",
                    "דוח התאמות בנק",
                    "ביטול התאמות בנק",
                    "רשימת עסקים",
                    "רשיון שימוש",
                    "אישור רישום מס הכנסה",
                    "יציאה",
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
                    "חשבונית-קליטה מפנקס",
                    "מסמכים נוספים...",
                    "הפקת מסמכים מרוכזת",
                    "קובץ רשות שיווק",
                    "דוח בולים",
                    "קוד הפעלה רשות שיווק",
                    "העתקת מסמכים",
                    "דוח מסמכים",
                    "דוח רווח למסמכים",
                    "דוח רווח לפי פריטים",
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
                    "דוח תורים מוזמנים",
                    "דוח מכירות לתקופה",
                    "דוח קניות לתקופה",
                    "דוח סכומים לגביה",
                    "דוחות קופות רשומות",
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
                    "הקמה/עדכון קופות רשומות",
                    "הקמה/עדכון מבצעים לקופות רשומות",
                    "הקמה/עדכון מועדונים",
                    "קוד הפעלה קופות רשומות",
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
                    "אתר אודן",
                    "עיצוב ממשק משתמש",
                    "מחשבון",
                    "שחרור משתמשים",
                ],
            ),
        ];
        assert_eq!(MENUS, expected);
    }
}
