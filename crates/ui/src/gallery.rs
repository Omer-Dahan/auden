//! `AUDEN_PAGE=kit`: every kit component in its states on one page, for visual review. No menu
//! leads here. States are forced through the helpers the live controls use, so what is drawn here
//! is what the app draws; the words are made-up samples.

use chrono::NaiveDate;
use gpui::{AnyElement, Context, Div, Entity, SharedString, Stateful, Window, div, prelude::*, px};

use crate::field::{Field, Held};
use crate::kit::{self, Icon, RowState, State, Tone, Variant, t};
use crate::theme as th;

const TONES: [(Tone, &str); 5] = [
    (Tone::Neutral, "ניטרלי"),
    (Tone::Ok, "תקין"),
    (Tone::Warn, "אזהרה"),
    (Tone::Bad, "שגיאה"),
    (Tone::Accent, "לתשומת לב"),
];

pub struct Gallery {
    plain: Entity<Field>,
    focused: Entity<Field>,
    refused: Entity<Field>,
    disabled: Entity<Field>,
}

impl Gallery {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut field = |latin: bool, text: &str, held: Option<Held>| {
            cx.new(|cx| {
                let mut field = Field::new(latin, cx);
                field.set(text, cx);
                if let Some(held) = held {
                    field.hold(held);
                }
                field
            })
        };
        Gallery {
            plain: field(false, "נגרות אלון", None),
            focused: field(false, "קפה הגינה", Some(Held::Focused)),
            refused: field(true, "51345678", None),
            disabled: field(true, "513456780", Some(Held::Disabled)),
        }
    }

    fn buttons(&self) -> Div {
        let cell = || div().w(px(132.)).flex().justify_center();
        let name = |text: &str| div().w(px(120.)).child(kit::small(t(text)));
        let line = || kit::row().items_center().gap(px(th::S_12));
        let states = [
            (State::Rest, "רגיל"),
            (State::Hover, "ריחוף"),
            (State::Focus, "מיקוד"),
            (State::Pressed, "לחוץ"),
        ];
        let head = line()
            .child(name(""))
            .children(states.map(|(_, s)| cell().child(kit::small(t(s)))))
            .child(cell().child(kit::small(t("לא זמין"))));
        let tones = [
            (Variant::Primary, "ראשי"),
            (Variant::Standard, "משני"),
            (Variant::Quiet, "משני שקט"),
            (Variant::Subtle, "שקוף"),
            (Variant::Danger, "הרסני"),
            (Variant::DangerQuiet, "הרסני שקט"),
            (Variant::SubtleDanger, "הרסני שקוף"),
        ];
        let rows = tones.into_iter().enumerate().map(|(v, (variant, tone))| {
            line()
                .child(name(tone))
                .children(states.into_iter().enumerate().map(|(s, (state, _))| {
                    cell().child(kit::button_in(
                        ("kit-b", v * 8 + s),
                        t("שמירה"),
                        variant,
                        state,
                    ))
                }))
                .child(cell().child(kit::disabled_button(("kit-off", v), t("שמירה"))))
        });
        kit::card().child(head).children(rows)
    }

    fn fields(&self) -> Div {
        let boxed = |field: &Entity<Field>| div().w(px(260.)).child(field.clone());
        let row = |title: &str| kit::setting(t(title));
        kit::stack(vec![
            row("רגיל").end(boxed(&self.plain)),
            row("במיקוד").end(boxed(&self.focused)),
            row("שגיאה")
                .err(Some(t("מספר עוסק הוא 9 ספרות")))
                .end(boxed(&self.refused)),
            row("לא זמין")
                .sub(t("לעסק כבר יש ספר חשבונות"))
                .end(boxed(&self.disabled)),
        ])
    }

    fn dropdowns(&self) -> Div {
        let kinds = ["חשבונית מס", "קבלה", "הצעת מחיר"];
        let options = || kit::choices(kinds.map(t));
        let caption = |text: &str, control: AnyElement| {
            kit::col()
                .gap(px(th::S_4))
                .child(kit::small(t(text)))
                .child(control)
        };
        let closed = kit::combo("kit-closed", options(), 0, |_, _, _| {});
        let mut items = options();
        items[0].checked = true;
        items.push(kit::MenuItem::new(t("מחיקה")).danger());
        let open = kit::menu_box("kit-open")
            .w(px(220.))
            .children(kit::menu_rows(
                &"kit-item".into(),
                items,
                1,
                true,
                |_, _, _| {},
            ));
        let more = |id: &'static str| {
            kit::more(
                id.into(),
                vec![kit::MenuItem::new(t("עריכה"))],
                |_, _, _| {},
            )
        };
        let focused =
            kit::ring(kit::ring_border(div().rounded(px(th::R_CTL)))).child(more("kit-m2"));
        kit::card().child(
            kit::row()
                .items_start()
                .gap(px(th::S_24))
                .child(caption("סגור", closed.into_any_element()))
                .child(caption("פתוח, פריט מודגש", open.into_any_element()))
                .child(caption("כפתור פעולות", more("kit-m1").into_any_element()))
                .child(caption("במיקוד", focused.into_any_element())),
        )
    }

    /// Every other interactive shape at rest, under the pointer and held down.
    fn shapes(&self) -> Div {
        type Look = fn(Stateful<Div>) -> Stateful<Div>;
        let cell = || div().w(px(220.)).flex().justify_center();
        let name = |text: &str| div().w(px(120.)).child(kit::small(t(text)));
        let line = || kit::row().items_center().gap(px(th::S_12));
        let sample = |id: (&'static str, usize)| {
            kit::ring_border(kit::row().id(id))
                .w(px(200.))
                .px(px(th::S_12))
                .py(px(th::S_8))
                .rounded(px(th::R_CTL))
                .child(kit::para(t("עריכה")).text_color(th::ink()))
        };
        let shape = |label: &str, looks: [Look; 2], make: &dyn Fn(usize) -> Stateful<Div>| {
            let [hover, press] = looks;
            line()
                .child(name(label))
                .child(cell().child(make(0)))
                .child(cell().child(hover(make(1))))
                // The pointer is still over a shape that is held down.
                .child(cell().child(press(hover(make(2)))))
        };
        let head = line()
            .child(name(""))
            .children(["רגיל", "ריחוף", "לחוץ"].map(|s| cell().child(kit::small(t(s)))));
        kit::card()
            .child(head)
            .child(shape(
                "כרטיס",
                [kit::hover_card, kit::press_box],
                &|n| {
                    kit::setting(t("מע\"מ"))
                        .link(("kit-s-card", n), None, |_| {})
                        .w(px(200.))
                },
            ))
            .child(shape(
                "כפתור סמל",
                [kit::hover_card, kit::press_box],
                &|n| kit::icon_button(("kit-s-icon", n), Icon::More, 18., th::ink()),
            ))
            .child(shape("מתג", [kit::hover_card, kit::press_box], &|n| {
                kit::toggle(("kit-s-toggle", n), true)
            }))
            .child(shape(
                "קישור",
                [kit::hover_link, kit::press_link],
                &|n| kit::button(("kit-s-link", n), t("לכל המסמכים"), Variant::Subtle),
            ))
            .child(shape(
                "פריט בתפריט",
                [kit::hover_item, kit::press_item],
                &|n| sample(("kit-s-item", n)),
            ))
            .child(shape("שורה", [kit::hover_row, kit::press_row], &|n| {
                sample(("kit-s-row", n))
            }))
            .child(shape(
                "לשונית",
                [kit::hover_tab, kit::press_tab],
                &|n| kit::tab(("kit-s-tab", n), t("לפי חודש"), false),
            ))
    }

    fn tables(&self) -> Div {
        let headers = || ["לקוח", "תאריך", "מצב", "סכום"].map(t).to_vec();
        let row = |name: &str, day: u32, state: &str, tone: Tone, sum: i64| -> Vec<AnyElement> {
            let date = NaiveDate::from_ymd_opt(2026, 11, day).unwrap_or_default();
            vec![
                kit::value(t(name)).into_any_element(),
                kit::date(date).into_any_element(),
                kit::status(t(state), tone).into_any_element(),
                kit::money(sum).into_any_element(),
            ]
        };
        let long = "שורה לחוצה עם שם לקוח ארוך מאוד שלא נכנס בעמודה ולכן נחתך בסופו";
        let rows = vec![
            row("שורה רגילה", 1, "שולם", Tone::Ok, 118_000),
            row("שורה בריחוף", 11, "פתוח", Tone::Accent, 2_450_050),
            row("שורה נבחרת", 17, "באיחור", Tone::Bad, 31_240),
            row(long, 28, "שולם", Tone::Ok, 111_111_111),
        ];
        let forced = [
            (1, RowState::Hover),
            (2, RowState::Selected),
            (3, RowState::Pressed),
        ];
        kit::groups()
            .gap(px(th::S_12))
            .child(kit::table_in(
                headers(),
                &[2., 1., 1., 1.2],
                &[1, 3],
                rows,
                &forced,
            ))
            .child(kit::empty_state(
                Icon::Document,
                t("עדיין לא הופקו מסמכים"),
                Some(kit::button(
                    "kit-empty",
                    t("הפקת המסמך הראשון"),
                    Variant::Primary,
                )),
            ))
            .child(kit::no_results(
                t("אין מסמכים שמתאימים לסינון"),
                kit::clear_filter("kit-clear"),
            ))
            .child(kit::card().child(kit::empty(t("טוען…"))))
    }

    fn tabs(&self) -> Div {
        let options = ["לפי חודש", "לפי לקוח", "לפי פריט"].map(t).to_vec();
        let held = |label: &str, tab: gpui::Stateful<Div>| {
            kit::col()
                .items_center()
                .child(kit::small(t(label)))
                .child(tab)
        };
        let tab = |id: &'static str| kit::tab(id, t("לשונית"), false);
        kit::card().child(
            kit::row()
                .items_end()
                .gap(px(th::S_24))
                .child(kit::tabs("kit-tabs", options, 0, |_, _, _| {}))
                .child(held("ריחוף", kit::hover_tab(tab("kit-tab-hover"))))
                .child(held("מיקוד", kit::ring(tab("kit-tab-focus")))),
        )
    }

    fn states(&self) -> Div {
        let banners = TONES
            .map(|(tone, name)| kit::banner(tone, t(name), Some(t("שורה אחת שמסבירה מה קרה"))));
        let badges = kit::row()
            .gap(px(th::S_24))
            .children(TONES.map(|(tone, name)| kit::status(t(name), tone)));
        kit::groups()
            .gap(px(th::S_8))
            .children(banners)
            .child(kit::card().child(badges))
            .child(kit::card().child(kit::hero(
                Icon::Success,
                Tone::Ok,
                t("הספר מאוזן"),
                t("חובה וזכות שווים"),
            )))
    }

    fn settings(&self) -> Div {
        let link = |id: &'static str, title: &str| {
            kit::setting(t(title))
                .icon(Icon::Sliders)
                .link(id, Some(t("18%")), |_| {})
        };
        let number = kit::number(kit::value(kit::ltr("18")), t("אחוז"));
        kit::groups()
            .gap(px(th::S_8))
            .child(kit::stack(vec![
                kit::setting(t("מתג פועל")).end(kit::toggle("kit-on", true)),
                kit::setting(t("מתג כבוי")).end(kit::toggle("kit-off-switch", false)),
                kit::setting(t("מתג במיקוד")).end(kit::ring(kit::toggle("kit-ring", true))),
                kit::setting(t("שיעור מע\"מ")).end(number),
            ]))
            .child(link("kit-link", "שורת קישור"))
            .child(kit::hover_card(link("kit-link-hover", "שורת קישור בריחוף")))
            .child(kit::ring(link("kit-link-focus", "שורת קישור במיקוד")))
            .child(kit::note(t("הערה אחת מתחת לקבוצה")))
    }

    fn dialogs(&self) -> Div {
        let frame = kit::dialog_frame(
            t("למחוק את הכרטיס?"),
            t("אי אפשר לבטל את המחיקה."),
            kit::button("kit-dlg-ok", t("מחיקה"), Variant::Danger),
            kit::button("kit-dlg-cancel", t("ביטול"), Variant::Quiet),
        );
        let form = kit::form_card(
            t("עסק חדש"),
            [
                kit::disabled_button("kit-form-save", t("שמירה")),
                kit::button("kit-form-cancel", t("ביטול"), Variant::Standard),
            ],
            Some(t("השמירה נכשלה")),
            vec![kit::setting(t("שם העסק")).end(kit::value(t("נגרות אלון")))],
        );
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(th::S_16))
            .child(frame)
            .child(form)
    }

    fn toasts(&self) -> Div {
        let toast = |id: usize, tone: Tone, text: &str| {
            kit::toast_box(&kit::Toast {
                id,
                tone,
                text: t(text),
            })
        };
        kit::col()
            .gap(px(th::S_8))
            .child(toast(0, Tone::Ok, "הקבלה נשמרה"))
            .child(toast(1, Tone::Accent, "שער המטבע עודכן"))
            .child(toast(2, Tone::Warn, "שתי שורות דולגו בייבוא"))
            .child(toast(3, Tone::Bad, "הקובץ לא נשמר"))
            // Halfway through the fade and rise.
            .child(kit::toast_at(toast(4, Tone::Ok, "נשמר, בכניסה"), 90.))
    }

    /// A long action in its three states.
    fn progress(&self) -> Div {
        let words = kit::Wording {
            busy: "מייצאים קובץ CSV…",
            done: "קובץ ה-CSV נשמר",
            failed: "קובץ ה-CSV לא נשמר",
        };
        let states = [
            kit::Progress::Busy,
            kit::Progress::Done("exports/trial-balance.csv".into()),
            kit::Progress::Failed("אין הרשאת כתיבה לתיקייה".into()),
        ];
        kit::groups()
            .gap(px(th::S_8))
            .children(states.iter().map(|state| kit::progress(state, &words)))
    }

    fn marks(&self) -> Div {
        use Icon::*;
        let icons = [
            Home, List, People, Block, Server, Monitor, Sliders, Pulse, Page, Lock, Unlock, Shield,
            Clock, Calendar, Globe, Network, Key, Chat, Palette, Plug, Tag, Check, Chevron, Down,
            Up, More, Info, Warning, Error, Success, Book, Document, Wallet, Chart, Wrench,
            Minimize, Maximize, Close,
        ];
        kit::card()
            .child(
                kit::row()
                    .flex_wrap()
                    .gap(px(th::S_12))
                    .children(icons.map(|i| kit::icon(i, 20., th::ink()))),
            )
            .child(
                kit::row()
                    .items_center()
                    .gap(px(th::S_12))
                    .child(kit::busy_dot("kit-busy", th::signal()))
                    .child(kit::mono(kit::ltr("00:1A:2B:3C"))),
            )
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let section = |title: &str, body: Div| kit::group(t(title)).child(body);
        let body = kit::groups()
            .child(section("כפתורים", self.buttons()))
            .child(section("שדות טקסט", self.fields()))
            .child(section("רשימה נפתחת", self.dropdowns()))
            .child(section("ריחוף ולחיצה", self.shapes()))
            .child(section("טבלה", self.tables()))
            .child(section("לשוניות", self.tabs()))
            .child(section("הודעות ותגים", self.states()))
            .child(section("שורות הגדרה ומתגים", self.settings()))
            .child(section("חלונות", self.dialogs()))
            .child(section("הודעה קופצת", self.toasts()))
            .child(section("פעולה ארוכה", self.progress()))
            .child(section("סמלים", self.marks()));
        let subtitle: SharedString = t("כל רכיב בכל מצב, לבדיקה בעין");
        kit::page("kit", t("גלריית רכיבים"), subtitle, None, body)
    }
}
