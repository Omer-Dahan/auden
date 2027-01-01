//! The assistant's settings (עוזר AI): the server and model, the key, consent and approval of the
//! open business, and the log of what was sent. Also what the window needs of `auden-ai` that is
//! not about one screen: where the key is kept, and the scripted provider of the demo.

use std::path::{Path, PathBuf};

use auden_ai::actions::ACTIONS;
use auden_ai::{
    ApiKey, Endpoint, Gate, HttpRequest, HttpResponse, Transport, TransportError, fake,
};
use auden_core::business::BusinessNumber;
use auden_store::{AiBook, AiLogRow, AiSettings, Approval, BusinessDb, KeyStore, StoreError};
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, KeyDownEvent, Window, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::doc_new::{self, FormKey};
use crate::field::Field;
use crate::kit::{self, RowNav, Tone, Variant, ltr, t};
use crate::theme as th;

/// The lines of the log that are listed.
const LOG_ROWS: usize = 30;
const CHECK_MENU: &str = "ai-approval";
const LEAVES: &str = "שמות, טלפונים ומספרי זהות לא נשלחים. סכומים ותאריכים כן.";

/// Where the answers come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
    /// The configured server.
    Provider,
    /// A script that picks the first candidate of every row.
    Picks,
    /// A script that picks nothing.
    Nothing,
    /// A script that cannot be reached.
    Offline,
    /// A script that refuses the key.
    Refused,
}

impl Answers {
    /// The demo never talks to a server.
    pub fn default_here() -> Self {
        if demo() { Self::Picks } else { Self::Provider }
    }

    /// The gate of a scripted run. `Provider` has none of its own.
    pub fn scripted(self) -> Option<Result<Gate, auden_ai::AiError>> {
        (self != Self::Provider).then(|| {
            let endpoint = Endpoint::parse("https://demo.invalid/v1")?;
            let key = Some(ApiKey::new("demo-key"));
            let wire = Box::new(Demo(self));
            Ok(Gate::with_transport(endpoint, "demo", key, wire))
        })
    }
}

struct Demo(Answers);

impl Transport for Demo {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        match self.0 {
            Answers::Offline | Answers::Provider => Err(TransportError::Unreachable),
            Answers::Refused => Ok(HttpResponse {
                status: 401,
                body: Vec::new(),
            }),
            Answers::Nothing => fake::say("[]"),
            Answers::Picks => fake::say(&picks(request.body())),
        }
    }
}

/// The first candidate of every row of the question.
fn picks(body: &[u8]) -> String {
    let request: Value = serde_json::from_slice(body).unwrap_or_default();
    let rows: Value = request["messages"][1]["content"]
        .as_str()
        .and_then(|content| serde_json::from_str(content).ok())
        .unwrap_or_default();
    let picks: Vec<Value> = rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            json!({
                "row": row["row"],
                "candidate": row["candidates"][0]["candidate"],
                "why": "התאריכים קרובים וסוג התנועה מתאים לשורה",
            })
        })
        .collect();
    Value::Array(picks).to_string()
}

fn demo() -> bool {
    std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1")
}

/// The user's key folder. The demo and the tests keep theirs beside their throwaway registry.
pub fn key_store(db: &Path) -> Result<KeyStore, StoreError> {
    if demo() || cfg!(test) {
        let dir = db.parent().unwrap_or(db).join("ai-key-sample");
        Ok(KeyStore::at(dir))
    } else {
        KeyStore::for_user()
    }
}

/// What the registry holds, read on a visit.
#[derive(Default)]
struct Stored {
    settings: AiSettings,
    /// The last four characters of the key saved for the server above.
    key: Option<String>,
    /// A key is saved, but for another server.
    other_key: bool,
    book: Option<AiBook>,
    log: Vec<AiLogRow>,
    month_sends: usize,
}

fn read(db: &Path, number: Option<&BusinessNumber>) -> Result<Stored, StoreError> {
    let registry = BusinessDb::open(db)?;
    let settings = registry.ai_settings()?;
    let saved = key_store(db)?.stored()?;
    let (mine, other): (Vec<_>, Vec<_>) = saved
        .into_iter()
        .partition(|stored| stored.server == settings.server);
    let log = registry.ai_log(None)?;
    let month = chrono::Local::now().format("%Y-%m").to_string();
    Ok(Stored {
        key: mine.first().map(|s| s.key.last_four().to_owned()),
        other_key: !other.is_empty(),
        book: number.map(|n| registry.ai_book(n)).transpose()?,
        month_sends: log.iter().filter(|row| row.at.starts_with(&month)).count(),
        log,
        settings,
    })
}

#[derive(Clone)]
enum Test {
    Busy,
    Done,
    Failed(String),
}

pub struct AiAssistant {
    db: PathBuf,
    book: Option<String>,
    stored: Result<Stored, String>,
    server: Entity<Field>,
    model: Entity<Field>,
    key: Entity<Field>,
    /// The box for a new key is open although one is saved.
    replacing: bool,
    test: Option<Test>,
    /// What the last change said: a title, and whether it went through.
    said: Option<(Tone, String)>,
    log_open: bool,
    log_nav: RowNav,
    /// The send whose body is shown.
    body_of: Option<i64>,
    pub(crate) answers: Answers,
}

impl AiAssistant {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut field = |secret: bool| {
            let field = cx.new(|cx| {
                let field = Field::new(true, cx);
                if secret { field.secret() } else { field }
            });
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let (server, model, key) = (field(false), field(false), field(true));
        Self {
            db,
            book,
            stored: Err(String::new()),
            server,
            model,
            key,
            replacing: false,
            test: None,
            said: None,
            log_open: false,
            log_nav: RowNav::default(),
            body_of: None,
            answers: Answers::default_here(),
        }
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.visit(cx);
    }

    fn number(&self) -> Option<BusinessNumber> {
        self.book.as_deref()?.parse().ok()
    }

    /// Reads what is stored and drops what was typed.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.said = None;
        self.test = None;
        self.replacing = false;
        self.body_of = None;
        self.reload(cx);
        let settings = match &self.stored {
            Ok(stored) => stored.settings.clone(),
            Err(_) => AiSettings::default(),
        };
        self.server.update(cx, |f, cx| f.set(&settings.server, cx));
        self.model.update(cx, |f, cx| f.set(&settings.model, cx));
        self.key.update(cx, |f, cx| f.set("", cx));
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.stored = read(&self.db, self.number().as_ref()).map_err(|e| e.to_string());
        cx.notify();
    }

    fn typed(&self, field: &Entity<Field>, cx: &gpui::App) -> String {
        field.read(cx).text().trim().to_owned()
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        self.stored.as_ref().is_ok_and(|stored| {
            self.typed(&self.server, cx).trim_end_matches('/') != stored.settings.server
                || self.typed(&self.model, cx) != stored.settings.model
        })
    }

    /// Keeps the outcome of a change and reads the book again.
    fn settle(&mut self, outcome: Result<&str, String>, cx: &mut Context<Self>) {
        self.said = Some(match outcome {
            Ok(done) => (Tone::Ok, done.to_owned()),
            Err(error) => (Tone::Bad, error),
        });
        self.test = None;
        self.reload(cx);
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Ok(stored) = &self.stored else { return };
        let before = stored.settings.clone();
        let (address, model) = (self.typed(&self.server, cx), self.typed(&self.model, cx));
        let saved = (|| {
            let server = if address.is_empty() {
                String::new()
            } else {
                Endpoint::parse(&address)
                    .map_err(|e| e.to_string())?
                    .as_str()
                    .to_owned()
            };
            let after = AiSettings {
                server,
                model,
                ..before.clone()
            };
            let text = |e: StoreError| e.to_string();
            let keys = key_store(&self.db).map_err(text)?;
            let registry = BusinessDb::open(&self.db).map_err(text)?;
            registry.set_ai_settings(&after, &keys).map_err(text)?;
            Ok::<_, String>(after)
        })();
        match saved {
            Ok(after) => {
                let moved = !before.server.is_empty() && after.server != before.server;
                self.server.update(cx, |f, cx| f.set(&after.server, cx));
                self.model.update(cx, |f, cx| f.set(&after.model, cx));
                let done = if moved {
                    "נשמר. כתובת השרת השתנתה: ההסכמות בוטלו ויש להקליד את המפתח מחדש"
                } else {
                    "ההגדרות נשמרו"
                };
                self.settle(Ok(done), cx);
            }
            Err(error) => self.settle(Err(error), cx),
        }
    }

    fn save_key(&mut self, cx: &mut Context<Self>) {
        let Ok(stored) = &self.stored else { return };
        let server = stored.settings.server.clone();
        let typed = self.typed(&self.key, cx);
        if typed.is_empty() {
            return;
        }
        let saved = key_store(&self.db)
            .and_then(|keys| keys.save(&server, &typed))
            .map_err(|e| e.to_string());
        if saved.is_ok() {
            self.key.update(cx, |f, cx| f.set("", cx));
            self.replacing = false;
        }
        self.settle(saved.map(|()| "המפתח נשמר"), cx);
    }

    fn delete_key(&mut self, cx: &mut Context<Self>) {
        let deleted = key_store(&self.db)
            .and_then(|keys| keys.delete())
            .map_err(|e| e.to_string());
        self.settle(deleted.map(|_| "המפתח נמחק"), cx);
    }

    /// Asks the server for its models, which sends nothing of any book.
    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Ok(stored) = &self.stored else { return };
        let settings = stored.settings.clone();
        let (db, answers) = (self.db.clone(), self.answers);
        self.said = None;
        self.test = Some(Test::Busy);
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let gate = match answers.scripted() {
                Some(gate) => gate,
                None => (|| {
                    let endpoint = Endpoint::parse(&settings.server)?;
                    let key = key_store(&db)?.key_for(&settings.server)?;
                    let key = key.map(|key| ApiKey::new(key.reveal()));
                    Ok(Gate::new(endpoint, settings.model, key))
                })(),
            };
            gate.and_then(|gate| gate.check_connection())
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            let _ = view.update(cx, |view, cx| {
                // A visit or a change meanwhile has moved on.
                if matches!(view.test, Some(Test::Busy)) {
                    view.test = Some(match outcome {
                        Ok(()) => Test::Done,
                        Err(error) => Test::Failed(error),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn change_book(&mut self, change: impl FnOnce(&mut AiBook), cx: &mut Context<Self>) {
        let Some(number) = self.number() else { return };
        let Ok(Some(mut book)) = self.stored.as_ref().map(|s| s.book.clone()) else {
            return;
        };
        change(&mut book);
        let saved = BusinessDb::open(&self.db)
            .and_then(|registry| registry.set_ai_book(&number, &book))
            .map_err(|e| e.to_string());
        self.settle(saved.map(|()| "ההגדרות של העסק נשמרו"), cx);
    }

    /// Ctrl+Enter saves what the focus is on; Enter walks the boxes.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                if self.key.focus_handle(cx).is_focused(window) {
                    self.save_key(cx);
                } else if self.dirty(cx) {
                    self.save_settings(cx);
                }
                true
            }
            Some(FormKey::Next) => {
                let boxes = [self.server.focus_handle(cx), self.model.focus_handle(cx)];
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => false,
        }
    }

    /// `AUDEN_DIALOG=ai-empty|ai-key-saved|ai-refused`, only over the demo.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        if !demo() {
            return;
        }
        if step != "ai-empty" {
            self.server
                .update(cx, |f, cx| f.set("https://api.example.com/v1", cx));
            self.model.update(cx, |f, cx| f.set("sample-model", cx));
            self.save_settings(cx);
            self.key.update(cx, |f, cx| f.set("sample-key-4f2a", cx));
            self.save_key(cx);
            self.change_book(|book| book.consent = true, cx);
            self.said = None;
        }
        if step == "ai-refused" {
            self.answers = Answers::Refused;
            self.test_connection(cx);
        }
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let stored = match &self.stored {
            Ok(stored) => stored,
            Err(e) => {
                let title = t("אי אפשר לקרוא את הגדרות העוזר");
                return kit::banner(Tone::Bad, title, Some(t(e)));
            }
        };
        let said = self
            .said
            .as_ref()
            .map(|(tone, text)| kit::banner(*tone, t(text), None));
        let test = self.test.as_ref().map(|test| match test {
            Test::Busy => kit::busy("בודקים את החיבור. לא נשלחים נתוני ספר", None),
            Test::Done => kit::saved(t("השרת ענה והמפתח התקבל"), None),
            Test::Failed(error) => kit::banner(Tone::Bad, t("בדיקת החיבור נכשלה"), Some(t(error))),
        });
        let server = self.server_group(stored, cx);
        let business = self.business_group(stored, cx);
        let log = self.log_group(stored, cx);
        kit::groups()
            .children(said)
            .child(server)
            .children(test)
            .child(business)
            .child(log)
            .child(kit::note(t(
                "Enter לשדה הבא, Ctrl+Enter שמירה. המפתח נשמר למשתמש הזה במחשב הזה בלבד",
            )))
    }

    fn server_group(&self, stored: &Stored, cx: &mut Context<Self>) -> Div {
        let boxed = |field: &Entity<Field>| div().w(px(320.)).child(field.clone());
        let save = if self.dirty(cx) {
            kit::button("ai-save", t("שמירת השרת והדגם"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save_settings(cx)))
        } else {
            kit::disabled_button("ai-save", t("שמירת השרת והדגם"))
        };
        let configured = !stored.settings.server.is_empty();
        let mut rows = vec![
            kit::setting(t("כתובת השרת"))
                .sub(t("https, או http לשרת במחשב הזה"))
                .end(boxed(&self.server)),
            kit::setting(t("שם הדגם"))
                .sub(t("דגם שתומך בכלים"))
                .end(boxed(&self.model)),
            kit::setting(t("")).end(save),
        ];
        let key_row = kit::setting(t("מפתח"));
        rows.push(match &stored.key {
            _ if !configured => key_row.sub(t("קודם שומרים כתובת שרת")).end(div()),
            Some(last) if !self.replacing => {
                let saved = format!("נשמר, מסתיים ב-{}", ltr(last));
                let replace = kit::button("ai-key-replace", t("החלפה"), Variant::Standard)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.replacing = true;
                        doc_new::focus_on(&this.key.focus_handle(cx), window, cx);
                        cx.notify();
                    }));
                let delete = kit::button("ai-key-delete", t("מחיקה"), Variant::DangerQuiet)
                    .on_click(cx.listener(|this, _, _, cx| this.delete_key(cx)));
                let buttons = kit::row().gap(px(th::S_8)).child(replace).child(delete);
                key_row.sub(t(&saved)).end(buttons)
            }
            _ => {
                let hint = if stored.other_key {
                    "המפתח השמור נכתב לשרת אחר ולא יישלח"
                } else if cfg!(windows) {
                    "נשמר מוצפן למשתמש הזה"
                } else {
                    "הקובץ אינו מוצפן ורק המשתמש שלך יכול לקרוא אותו"
                };
                let save = kit::button("ai-key-save", t("שמירת המפתח"), Variant::Standard)
                    .on_click(cx.listener(|this, _, _, cx| this.save_key(cx)));
                let controls = kit::row()
                    .gap(px(th::S_8))
                    .child(div().w(px(220.)).child(self.key.clone()))
                    .child(save);
                key_row.sub(t(hint)).end(controls)
            }
        });
        let check: AnyElement = if configured && !self.dirty(cx) {
            kit::button("ai-test", t("בדיקת חיבור"), Variant::Standard)
                .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx)))
                .into_any_element()
        } else {
            kit::disabled_button("ai-test", t("בדיקת חיבור")).into_any_element()
        };
        rows.push(
            kit::setting(t("חיבור"))
                .sub(t("הבדיקה לא שולחת נתוני ספר"))
                .end(check),
        );
        kit::group(t("ספק")).child(kit::stack(rows))
    }

    fn business_group(&self, stored: &Stored, cx: &mut Context<Self>) -> Div {
        let group = kit::group(t("בעסק הזה"));
        let Some(book) = &stored.book else {
            return group.child(kit::card().child(kit::para(t("לא נבחר עסק"))));
        };
        let consent = book.consent;
        let cloud: AnyElement = if stored.settings.server.is_empty() {
            kit::para(t("קודם שומרים כתובת שרת")).into_any_element()
        } else {
            kit::toggle("ai-cloud", consent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_book(|book| book.consent = !consent, cx)
                }))
                .into_any_element()
        };
        let mut rows = vec![kit::setting(t("שליחה לענן")).sub(t(LEAVES)).end(cloud)];
        for action in &ACTIONS {
            let auto =
                book.approval == Approval::Auto && book.auto_actions.iter().any(|a| a == action.id);
            let view = cx.entity();
            let choice = kit::combo(
                CHECK_MENU,
                kit::choices([t("באישור בלבד"), t("אוטומטית כשההתאמה חד-משמעית")]),
                usize::from(auto),
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        this.change_book(
                            |book| {
                                book.auto_actions.retain(|a| a != action.id);
                                if i == 1 {
                                    book.auto_actions.push(action.id.to_owned());
                                }
                                book.approval = if book.auto_actions.is_empty() {
                                    Approval::Ask
                                } else {
                                    Approval::Auto
                                };
                            },
                            cx,
                        )
                    })
                },
            );
            let title = format!("שמירת הצעות: {}", action.label);
            rows.push(
                kit::setting(t(&title))
                    .sub(t("הפרש עמלה נרשם תמיד באישור"))
                    .end(div().w(px(280.)).child(choice)),
            );
        }
        group.child(kit::stack(rows))
    }

    fn log_group(&self, stored: &Stored, cx: &mut Context<Self>) -> Div {
        let count = format!("{} שליחות החודש", ltr(stored.month_sends.to_string()));
        let open = self.log_open;
        let label = if open { "הסתרה" } else { "הצגה" };
        let show = kit::button("ai-log", t(label), Variant::Standard).on_click(cx.listener(
            move |this, _, _, cx| {
                this.log_open = !open;
                this.body_of = None;
                cx.notify();
            },
        ));
        let head = kit::stack(vec![
            kit::setting(t(&count))
                .sub(t("מה שנשלח נשמר 30 יום, אחרי ההסתרה"))
                .end(show),
        ]);
        let group = kit::group(t("יומן שליחה")).child(head);
        if !open {
            return group;
        }
        let rows: Vec<&AiLogRow> = stored.log.iter().take(LOG_ROWS).collect();
        if rows.is_empty() {
            return group.child(kit::card().child(kit::para(t("עוד לא נשלח דבר"))));
        }
        let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
        let cells = self
            .log_nav
            .rows(&ids, cx)
            .into_iter()
            .zip(&rows)
            .map(|(nav, row)| {
                let at = row.at.get(..16).unwrap_or(&row.at).replace('T', " ");
                let cells = vec![
                    div().child(ltr(at)).into_any_element(),
                    div().child(ltr(&row.server)).into_any_element(),
                    div().child(ltr(row.bytes.to_string())).into_any_element(),
                    div().child(ltr(row.tokens.to_string())).into_any_element(),
                    div().child(t(&row.outcome)).into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        let headers = ["זמן", "שרת", "בתים", "טוקנים", "תוצאה"].map(t);
        let view = cx.entity();
        let table = kit::table_nav(
            headers.to_vec(),
            &[1.4, 2.0, 0.8, 0.8, 1.6],
            &[0, 2, 3],
            cells,
            move |id, _, cx| {
                view.update(cx, |this, cx| {
                    this.body_of = (this.body_of != Some(id)).then_some(id);
                    cx.notify();
                })
            },
        );
        let body = self.body_of.and_then(|id| {
            let row = rows.iter().find(|row| row.id == id)?;
            Some(match &row.body {
                Some(body) => kit::card().child(kit::mono(ltr(body)).w_full()),
                None => kit::card().child(kit::para(t("הגוף נמחק אחרי 30 יום"))),
            })
        });
        group
            .child(table)
            .child(kit::note(t("Enter על שורה מציג את מה שנשלח בה")))
            .children(body)
    }
}
