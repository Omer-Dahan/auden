//! "חיפוש התאמות" on the bank page: what would leave, the run and its stop, the proposals with
//! their marks, and the undo of what was saved by itself. The matching itself is `auden-ai`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use auden_ai::AiError;
use auden_ai::actions::bank_match::{
    self, Control, Gathered, MAX_AUTO, Proposal, Run, Saved, Scope, Source, Stage,
};
use auden_core::bank_recon::DEFAULT_WINDOW_DAYS;
use auden_core::business::BusinessNumber;
use auden_store::{BankAccount, BookDb, BusinessDb, Channel, StoreError};
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Stateful, Window, div, prelude::*, px,
};

use crate::ai_settings::{Answers, key_store};
use crate::doc_new;
use crate::documents::{day, ils};
use crate::field::{AccountPicker, Picked};
use crate::journal;
use crate::kit::{self, Icon, RowNav, Tone, Variant, ltr, t};
use crate::theme as th;

/// The largest difference taken for a bank fee, in agorot.
const MAX_FEE: i64 = 5_000;
const LABEL: &str = "חיפוש התאמות";

pub enum Event {
    /// Matches were written or taken back.
    Saved,
    /// Open the assistant's settings.
    Settings,
}

/// What a run found and what became of it.
struct Found {
    scope: Scope,
    gathered: Gathered,
    /// Only those still waiting for a decision.
    proposals: Vec<Proposal>,
    marked: BTreeSet<usize>,
    /// Why the model's answer is missing.
    problem: Option<String>,
    /// Whether the way out of the problem is in the settings.
    to_settings: bool,
    notes: Vec<String>,
    /// Each row as it is here and as it was sent, for "what was sent".
    sent: Vec<(String, String)>,
    show_sent: bool,
    /// What an automatic run saved and may still be taken back.
    unasked: Vec<Saved>,
    said: Option<(Tone, String)>,
}

enum Step {
    Closed,
    Preview {
        scope: Scope,
        rows: Vec<(String, String)>,
        asked: usize,
    },
    Running {
        scope: Scope,
        control: Arc<Control>,
        rows: usize,
        /// What the code found by itself, shown if the run is stopped.
        local: Box<(Gathered, Vec<Proposal>)>,
        sent: Vec<(String, String)>,
    },
    Done(Box<Found>),
}

pub struct BankAi {
    db: PathBuf,
    book: Option<String>,
    step: Step,
    fee: Entity<AccountPicker>,
    fee_account: Option<u32>,
    nav: RowNav,
    start_focus: FocusHandle,
    /// The stop, send or close button, whichever the step offers first.
    action_focus: FocusHandle,
    /// The proposals take the focus at the next draw.
    land: bool,
    pub(crate) answers: Answers,
}

impl EventEmitter<Event> for BankAi {}

impl Drop for BankAi {
    fn drop(&mut self) {
        self.cancel_run();
    }
}

impl BankAi {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let fee = cx.new(|cx| AccountPicker::new("בלי חיפוש עמלות", cx));
        cx.subscribe(&fee, |this: &mut Self, _, &Picked(code), cx| {
            this.fee_account = code;
            if let Step::Preview { scope, .. } = &this.step {
                let account = scope.account;
                this.preview(account, cx);
            }
        })
        .detach();
        let handle = || cx.focus_handle().tab_index(0).tab_stop(true);
        let (start_focus, action_focus) = (handle(), handle());
        Self {
            db,
            book,
            step: Step::Closed,
            fee,
            fee_account: None,
            nav: RowNav::default(),
            start_focus,
            action_focus,
            land: false,
            answers: Answers::default_here(),
        }
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.close(cx);
        self.book = book;
        self.fee_account = None;
    }

    fn cancel_run(&self) {
        if let Step::Running { control, .. } = &self.step {
            control.stop();
        }
    }

    /// Cancels a run and drops everything it showed.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.step = Step::Closed;
        self.land = false;
        cx.notify();
    }

    pub fn start_button(&self) -> Stateful<Div> {
        kit::button("bank-search", t(LABEL), Variant::Standard).track_focus(&self.start_focus)
    }

    fn number(&self) -> Result<BusinessNumber, String> {
        let book = self.book.as_deref().unwrap_or_default();
        book.parse().map_err(|_| "לא נבחר עסק".to_owned())
    }

    fn open(&self) -> Result<(BusinessDb, BookDb, BusinessNumber), String> {
        let text = |e: StoreError| e.to_string();
        let number = self.number()?;
        let registry = BusinessDb::open(&self.db).map_err(text)?;
        let book = registry.open_book_as(&number, Channel::Ai).map_err(text)?;
        Ok((registry, book, number))
    }

    fn scope(&self, account: BankAccount) -> Scope {
        Scope {
            account,
            window: DEFAULT_WINDOW_DAYS,
            fee_account: self.fee_account,
            max_fee: MAX_FEE,
        }
    }

    fn show_accounts(&mut self, cx: &mut Context<Self>) {
        let accounts = self
            .open()
            .ok()
            .filter(|(_, book, _)| !book.single_entry())
            .and_then(|(_, book, _)| book.list_accounts().ok())
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a.code, a.name))
            .collect();
        let code = self.fee_account;
        self.fee
            .update(cx, |picker, cx| picker.show(accounts, code, cx));
    }

    /// The button of the page. The first send of a business shows what would leave; later runs go.
    pub fn start(&mut self, account: BankAccount, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        if matches!(self.step, Step::Running { .. }) {
            return;
        }
        self.show_accounts(cx);
        let sent_before = self.open().ok().is_some_and(|(registry, _, number)| {
            let log = registry.ai_log(Some(&number)).unwrap_or_default();
            log.iter().any(|row| row.action == bank_match::ID)
        });
        if sent_before {
            self.run(account, cx);
        } else {
            self.preview(account, cx);
        }
        doc_new::focus_on(&self.action_focus, window, cx);
    }

    /// Shows what would leave, unless there is nothing to ask or no way to ask it.
    fn preview(&mut self, account: BankAccount, cx: &mut Context<Self>) {
        let scope = self.scope(account);
        let prepared = self.open().and_then(|(registry, book, _)| {
            bank_match::prepare(&registry, &book, &scope).map_err(|e| e.to_string())
        });
        match prepared {
            Ok(preview) if !preview.gathered.undecided.is_empty() && self.barrier().is_none() => {
                self.step = Step::Preview {
                    scope,
                    asked: preview.gathered.undecided.len(),
                    rows: preview.texts,
                };
                cx.notify();
            }
            _ => self.run(account, cx),
        }
    }

    /// Why the provider cannot be asked at all, known without trying.
    fn barrier(&self) -> Option<AiError> {
        if self.answers != Answers::Provider {
            return None;
        }
        let gate = (|| {
            let registry = BusinessDb::open(&self.db)?;
            let number = self.book.as_deref().unwrap_or_default();
            let number = number.parse().map_err(StoreError::from)?;
            auden_ai::gate_for(&registry, &number, &key_store(&self.db)?)
        })();
        gate.err()
    }

    /// Runs off the UI thread; what the code finds by itself is read here first.
    fn run(&mut self, account: BankAccount, cx: &mut Context<Self>) {
        let scope = self.scope(account);
        let prepared = self.open().and_then(|(registry, book, _)| {
            bank_match::prepare(&registry, &book, &scope).map_err(|e| e.to_string())
        });
        let preview = match prepared {
            Ok(preview) => preview,
            Err(error) => return self.fail(scope, error, cx),
        };
        let asked = preview.gathered.undecided.len();
        let barrier = (asked > 0).then(|| self.barrier()).flatten();
        if asked == 0 || barrier.is_some() {
            let run = Run {
                checked: bank_match::Checked {
                    proposals: preview.local,
                    rejected: Vec::new(),
                },
                gathered: preview.gathered,
                tokens: Default::default(),
                stopped: false,
            };
            // Nothing is sent, so there is nothing to show as sent.
            return self.finish(scope, run, barrier, Vec::new(), cx);
        }
        let control = Arc::new(Control::default());
        self.step = Step::Running {
            scope,
            control: control.clone(),
            rows: asked,
            local: Box::new((preview.gathered, preview.local)),
            sent: preview.texts,
        };
        let (db, number, answers) = (self.db.clone(), self.number(), self.answers);
        let watched = control.clone();
        let job = cx.background_executor().spawn(async move {
            let number = number?;
            let text = |e: StoreError| e.to_string();
            let registry = BusinessDb::open(&db).map_err(text)?;
            let book = registry.open_book_as(&number, Channel::Ai).map_err(text)?;
            let gate = || match answers.scripted() {
                Some(gate) => gate,
                None => auden_ai::gate_for(&registry, &number, &key_store(&db)?),
            };
            bank_match::propose_watched(&registry, &book, &number, &scope, gate, &watched)
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            let _ = view.update(cx, |view, cx| {
                // Stopped, closed or restarted meanwhile: the answer is dropped.
                let sent = match &mut view.step {
                    Step::Running {
                        control: current,
                        sent,
                        ..
                    } if Arc::ptr_eq(current, &control) => std::mem::take(sent),
                    _ => return,
                };
                match outcome {
                    Ok((run, problem)) => view.finish(scope, run, problem, sent, cx),
                    Err(error) => view.fail(scope, error, cx),
                }
            });
        })
        .detach();
        // The stage is read from the run while it goes.
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let running = view.update(cx, |view, cx| {
                    cx.notify();
                    matches!(view.step, Step::Running { .. })
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn fail(&mut self, scope: Scope, error: String, cx: &mut Context<Self>) {
        let run = Run {
            checked: Default::default(),
            gathered: Gathered {
                scope,
                rows: Default::default(),
                lines: Default::default(),
                row_party: Default::default(),
                line_party: Default::default(),
                candidates: Vec::new(),
                certain: Vec::new(),
                undecided: Default::default(),
                left_out: 0,
            },
            tokens: Default::default(),
            stopped: false,
        };
        self.finish(scope, run, None, Vec::new(), cx);
        if let Step::Done(found) = &mut self.step {
            found.problem = Some(error);
        }
    }

    /// Shows the result, after saving what the business lets be saved unasked.
    fn finish(
        &mut self,
        scope: Scope,
        run: Run,
        problem: Option<AiError>,
        sent: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let to_settings = matches!(
            problem,
            Some(
                AiError::NotConfigured
                    | AiError::NoConsent
                    | AiError::NoKey
                    | AiError::KeyRejected
                    | AiError::NotFound
                    | AiError::NoNetwork
                    | AiError::NoTools
                    | AiError::BadUrl
            )
        );
        let mut notes = Vec::new();
        if run.stopped {
            notes.push("הדגם לא הגיע לתשובה בתוך מגבלת הסבבים".to_owned());
        }
        if !run.checked.rejected.is_empty() {
            let count = ltr(run.checked.rejected.len().to_string());
            notes.push(format!("בחירות של הדגם שנפסלו: {count}"));
        }
        if run.gathered.left_out > 0 {
            let count = ltr(run.gathered.left_out.to_string());
            notes.push(format!("שורות נוספות שלא נשלחו בריצה הזו: {count}"));
        }
        let mut found = Found {
            scope,
            gathered: run.gathered,
            proposals: run.checked.proposals,
            marked: BTreeSet::new(),
            problem: problem.map(|e| e.to_string()),
            to_settings,
            notes,
            sent,
            show_sent: false,
            unasked: Vec::new(),
            said: None,
        };
        self.save_unasked(&mut found, cx);
        self.nav = RowNav::default();
        self.step = Step::Done(Box::new(found));
        self.land = true;
        cx.notify();
    }

    fn save_unasked(&self, found: &mut Found, cx: &mut Context<Self>) {
        let Ok((registry, book, number)) = self.open() else {
            return;
        };
        if !bank_match::saves_unasked(&registry, &number).unwrap_or_default() {
            return;
        }
        let selected: BTreeSet<usize> = (0..found.proposals.len())
            .filter(|&at| found.proposals[at].may_save_unasked())
            .take(MAX_AUTO)
            .collect();
        if selected.is_empty() {
            return;
        }
        found.unasked = apply(&book, found, &selected);
        cx.emit(Event::Saved);
    }

    /// Ctrl+Enter: sends after the preview, or saves what is marked. False when it did neither.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &mut self.step {
            Step::Preview { scope, .. } => {
                let account = scope.account;
                self.run(account, cx);
                doc_new::focus_on(&self.action_focus, window, cx);
                true
            }
            Step::Done(found) if !found.marked.is_empty() => {
                let marked = std::mem::take(&mut found.marked);
                match self.open() {
                    Ok((_, book, _)) => {
                        let Step::Done(found) = &mut self.step else {
                            return true;
                        };
                        let saved = apply(&book, found, &marked).len();
                        let done = format!("נשמרו התאמות: {}", ltr(saved.to_string()));
                        if found.said.is_none() {
                            found.said = Some((Tone::Ok, done));
                        }
                        cx.emit(Event::Saved);
                    }
                    Err(error) => {
                        if let Step::Done(found) = &mut self.step {
                            found.said = Some((Tone::Bad, error));
                        }
                    }
                }
                self.land = true;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Esc stops a run; the next press closes. False when nothing was open.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.step {
            Step::Closed => return false,
            Step::Running { .. } => self.stop(window, cx),
            _ => {
                self.close(cx);
                doc_new::focus_on(&self.start_focus, window, cx);
            }
        }
        true
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_run();
        let Step::Running {
            scope, local, sent, ..
        } = std::mem::replace(&mut self.step, Step::Closed)
        else {
            return;
        };
        let (gathered, proposals) = *local;
        let note = "הריצה נעצרה. בקשה שכבר נשלחה לא חוזרת, והתשובה שלה לא תוצג";
        self.step = Step::Done(Box::new(Found {
            scope,
            gathered,
            proposals,
            marked: BTreeSet::new(),
            problem: None,
            to_settings: false,
            notes: vec![note.to_owned()],
            sent,
            show_sent: false,
            unasked: Vec::new(),
            said: None,
        }));
        self.nav = RowNav::default();
        doc_new::focus_on(&self.action_focus, window, cx);
        cx.notify();
    }

    fn undo_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.open();
        let Step::Done(found) = &mut self.step else {
            return;
        };
        found.said = Some(match opened {
            Ok((_, book, _)) => {
                let mut left = Vec::new();
                let mut failed = None;
                for (one, result) in bank_match::undo(&book, &found.unasked, &journal::user()) {
                    if let Err(error) = result {
                        left.push(one);
                        failed = Some(error.to_string());
                    }
                }
                found.unasked = left;
                match failed {
                    None => (Tone::Ok, "הריצה בוטלה, והשורות פתוחות שוב".to_owned()),
                    Some(error) => (Tone::Bad, error),
                }
            }
            Err(error) => (Tone::Bad, error),
        });
        cx.emit(Event::Saved);
        doc_new::focus_on(&self.action_focus, window, cx);
        cx.notify();
    }

    fn toggle(&mut self, at: i64, cx: &mut Context<Self>) {
        let (Step::Done(found), Ok(at)) = (&mut self.step, usize::try_from(at)) else {
            return;
        };
        if !found.marked.remove(&at) {
            found.marked.insert(at);
        }
        cx.notify();
    }

    /// `AUDEN_DIALOG=ai-preview|ai-running|ai-proposals|ai-none|ai-failed|ai-saved`, over the
    /// demo sample the page has made.
    pub fn script(&mut self, step: &str, account: BankAccount, cx: &mut Context<Self>) {
        self.answers = match step {
            "ai-none" => Answers::Nothing,
            "ai-failed" => Answers::Offline,
            _ => Answers::Picks,
        };
        self.show_accounts(cx);
        match step {
            "ai-preview" => self.preview(account, cx),
            "ai-running" => {
                // Held in the running state: no job is started.
                self.preview(account, cx);
                if let Step::Preview { scope, asked, .. } = &self.step {
                    let (scope, asked) = (*scope, *asked);
                    let control = Arc::new(Control::default());
                    control.reach(Stage::Asking);
                    let prepared = self.open().and_then(|(registry, book, _)| {
                        bank_match::prepare(&registry, &book, &scope).map_err(|e| e.to_string())
                    });
                    if let Ok(preview) = prepared {
                        self.step = Step::Running {
                            scope,
                            control,
                            rows: asked,
                            local: Box::new((preview.gathered, preview.local)),
                            sent: preview.texts,
                        };
                    }
                }
            }
            "ai-saved" => {
                if let Ok((registry, _, number)) = self.open() {
                    let mut choices = registry.ai_book(&number).unwrap_or_default();
                    choices.approval = auden_store::Approval::Auto;
                    choices.auto_actions = vec![bank_match::ID.to_owned()];
                    if let Err(error) = registry.set_ai_book(&number, &choices) {
                        eprintln!("the sample choices were not saved: {error}");
                    }
                }
                self.run(account, cx);
            }
            _ => self.run(account, cx),
        }
    }

    /// Moves the focus to the proposals when a run ends, only if it is still where the run left
    /// it: never out of a box somebody is typing in.
    pub fn take_land(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.land)
            || !(self.start_focus.is_focused(window) || self.action_focus.is_focused(window))
        {
            return;
        }
        if matches!(&self.step, Step::Done(found) if !found.proposals.is_empty()) {
            cx.defer_in(window, |this, window, cx| this.nav.focus(0, window, cx));
        }
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        match &self.step {
            Step::Closed => None,
            Step::Preview { rows, asked, .. } => Some(self.preview_card(rows, *asked, cx)),
            Step::Running { control, rows, .. } => {
                Some(self.running_card(control.stage(), *rows, cx))
            }
            Step::Done(found) => Some(self.found_card(found, cx)),
        }
    }

    fn preview_card(&self, rows: &[(String, String)], asked: usize, cx: &mut Context<Self>) -> Div {
        let send = kit::button("ai-send", t("שליחה"), Variant::Primary)
            .track_focus(&self.action_focus)
            .on_click(cx.listener(|this, _, window, cx| {
                this.confirm(window, cx);
            }));
        let cancel = kit::button("ai-cancel", t("ביטול"), Variant::Quiet).on_click(cx.listener(
            |this, _, window, cx| {
                this.escape(window, cx);
            },
        ));
        // Short lines: a long Hebrew paragraph does not wrap well.
        let count = format!(
            "לפני השליחה הראשונה בעסק הזה. שורות שיישלחו להכרעה: {}",
            ltr(asked.to_string())
        );
        let intro = [
            count.as_str(),
            "יוצאים תאריכים, סכומים ומילים כלליות, וכל שאר המלל מוסתר",
            "שם שמופיע כאן בסוגריים «» מוחלף בבקשה בקוד אקראי",
        ];
        let intro = div()
            .flex()
            .flex_col()
            .children(intro.map(|line| kit::fill(kit::para(t(line)))));
        let mut card = kit::card()
            .child(intro)
            .child(
                kit::row()
                    .items_end()
                    .gap(px(th::S_12))
                    .child(send)
                    .child(cancel)
                    .child(kit::labelled(
                        "חשבון עמלות (לא חובה)",
                        div().w(px(260.)).child(self.fee.clone()),
                    )),
            )
            .child(sent_rows(rows));
        card = card.child(kit::note(t("Ctrl+Enter שליחה, Esc ביטול")));
        kit::group(t("מה יוצא ומה מוסתר")).child(card)
    }

    fn running_card(&self, stage: Stage, rows: usize, cx: &mut Context<Self>) -> Div {
        let step = match stage {
            Stage::Gathering => "שלב 1 מתוך 3: איסוף השורות",
            Stage::Asking => "שלב 2 מתוך 3: שאלה לדגם",
            Stage::Checking => "שלב 3 מתוך 3: בדיקת ההצעות",
        };
        let what = format!(
            "מחפשים התאמות · שורות להכרעה: {} · {step}",
            ltr(rows.to_string())
        );
        let stop = kit::button("ai-stop", t("עצירה"), Variant::Standard)
            .track_focus(&self.action_focus)
            .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)));
        let line = kit::row()
            .items_center()
            .gap(px(th::S_12))
            .child(kit::busy_dot("ai-busy", th::signal()))
            .child(kit::para(t(&what)).flex_1().min_w(px(0.)))
            .child(stop);
        kit::card().child(line).child(kit::note(t("Esc עצירה")))
    }

    fn found_card(&self, found: &Found, cx: &mut Context<Self>) -> Div {
        let close = kit::button("ai-close", t("סגירה"), Variant::Subtle)
            .track_focus(&self.action_focus)
            .on_click(cx.listener(|this, _, window, cx| {
                this.escape(window, cx);
            }));
        let mut page = div().flex().flex_col().gap(px(th::S_12));
        if let Some(problem) = &found.problem {
            let mut banner = kit::banner(
                Tone::Warn,
                t("הדגם לא ענה. מוצגות רק התאמות שנמצאו במחשב"),
                Some(t(problem)),
            );
            if found.to_settings {
                banner = banner.child(
                    kit::button("ai-to-settings", t("להגדרות העוזר"), Variant::Standard)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Settings))),
                );
            }
            page = page.child(banner);
        }
        if !found.unasked.is_empty() {
            let title = format!(
                "נשמרו בלי אישור התאמות חד-משמעיות: {}",
                ltr(found.unasked.len().to_string())
            );
            let undo = kit::button("ai-undo", t("ביטול הריצה"), Variant::DangerQuiet)
                .on_click(cx.listener(|this, _, window, cx| this.undo_run(window, cx)));
            page = page.child(kit::banner(Tone::Ok, t(&title), None).child(undo));
        }
        if let Some((tone, text)) = &found.said {
            page = page.child(kit::banner(*tone, t(text), None));
        }
        for note in &found.notes {
            page = page.child(kit::note(t(note)));
        }
        if found.proposals.is_empty() {
            let none = "לא נמצאו התאמות נוספות";
            page = page.child(kit::card().child(kit::para(t(none))));
        } else {
            page = page.child(self.table(found, cx));
        }
        let explained: Vec<Div> = found
            .proposals
            .iter()
            .filter(|p| !p.why.is_empty())
            .map(|p| {
                let row = p.candidate.rows.first();
                let row = row.and_then(|id| found.gathered.rows.get(id));
                let about = row.map_or_else(String::new, |r| {
                    format!("{} · {} · ", ltr(day(r.date)), ltr(ils(r.amount)))
                });
                let text = format!("{about}הסבר הדגם: {}", without_codes(&p.why));
                kit::fill(kit::small(t(&text)))
            })
            .collect();
        page = page.children(explained);
        let marked = found.marked.len();
        let label = format!("אישור המסומנות ({})", ltr(marked.to_string()));
        let confirm = if marked > 0 {
            kit::button("ai-confirm", t(&label), Variant::Primary).on_click(cx.listener(
                |this, _, window, cx| {
                    this.confirm(window, cx);
                },
            ))
        } else {
            kit::disabled_button("ai-confirm", t(&label))
        };
        let mut foot = kit::row().items_center().gap(px(th::S_12));
        if !found.proposals.is_empty() {
            foot = foot.child(confirm);
        }
        foot = foot.child(close);
        if !found.sent.is_empty() {
            let shown = found.show_sent;
            let label = match (shown, found.problem.is_some()) {
                (true, _) => "הסתרה",
                (false, false) => "מה נשלח",
                (false, true) => "מה היה נשלח",
            };
            foot = foot.child(kit::link("ai-sent", t(label)).on_click(cx.listener(
                |this, _, _, cx| {
                    if let Step::Done(found) = &mut this.step {
                        found.show_sent = !found.show_sent;
                        cx.notify();
                    }
                },
            )));
        }
        page = page.child(foot);
        if found.show_sent {
            page = page.child(kit::card().child(sent_rows(&found.sent)));
        }
        page = page.child(kit::note(t(
            "רווח לסימון, Ctrl+Enter לאישור המסומנות, Esc לסגירה",
        )));
        kit::group(t("הצעות מחיפוש ההתאמות")).child(page)
    }

    fn table(&self, found: &Found, cx: &mut Context<Self>) -> Div {
        let ids: Vec<i64> = (0..).take(found.proposals.len()).collect();
        let rows = self
            .nav
            .rows(&ids, cx)
            .into_iter()
            .zip(&found.proposals)
            .enumerate()
            .map(|(at, (nav, proposal))| {
                let marked = found.marked.contains(&at);
                let bank: Vec<_> = proposal
                    .candidate
                    .rows
                    .iter()
                    .filter_map(|id| found.gathered.rows.get(id))
                    .collect();
                let book: Vec<_> = proposal
                    .candidate
                    .lines
                    .iter()
                    .filter_map(|id| found.gathered.lines.get(id))
                    .collect();
                let joined = |texts: Vec<&str>| t(&texts.join(" + "));
                let amount = bank.iter().map(|r| r.amount).sum();
                let date = bank.first().map(|r| kit::date(r.date).into_any_element());
                let mark = div()
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(th::S_4))
                    .border_1()
                    .border_color(th::line_strong())
                    .bg(if marked { th::signal() } else { th::surface() })
                    .children(marked.then(|| kit::icon(Icon::Check, 14., th::on_signal())));
                let id = nav.id();
                let mark = div()
                    .id(("ai-mark", at))
                    .cursor_pointer()
                    .child(mark)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)));
                let reason = reason(&found.gathered, proposal);
                let cells = vec![
                    mark.into_any_element(),
                    date.unwrap_or_else(|| div().into_any_element()),
                    div()
                        .child(joined(bank.iter().map(|r| &*r.description).collect()))
                        .into_any_element(),
                    kit::money(amount).into_any_element(),
                    div()
                        .child(joined(book.iter().map(|l| &*l.line.description).collect()))
                        .into_any_element(),
                    div().child(t(&reason)).into_any_element(),
                ];
                (nav, cells)
            })
            .collect();
        // The last heading is not empty, so the first column is not taken for actions.
        let headers = ["", "תאריך", "בדף", "סכום", "בספרים", "למה"].map(t);
        let view = cx.entity();
        let table = kit::table_nav(
            headers.to_vec(),
            &[0.3, 0.9, 1.7, 0.9, 1.7, 2.0],
            &[1, 3],
            rows,
            move |at, _, cx| view.update(cx, |this, cx| this.toggle(at, cx)),
        );
        div().child(div().id("ai-proposals").child(table))
    }
}

/// Saves `selected`, takes the saved ones out of the list and says why the rest were refused.
fn apply(book: &BookDb, found: &mut Found, selected: &BTreeSet<usize>) -> Vec<Saved> {
    let results = bank_match::apply(
        book,
        &found.scope,
        &found.proposals,
        selected,
        &journal::user(),
    );
    let mut saved = Vec::new();
    let mut gone = BTreeSet::new();
    found.said = None;
    for (at, result) in results {
        match result {
            Ok(one) => {
                saved.push(one);
                gone.insert(at);
            }
            Err(error) => {
                found.said = Some((Tone::Bad, format!("הצעה לא נשמרה: {error}")));
            }
        }
    }
    let mut at = 0;
    found.proposals.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    found.marked.clear();
    saved
}

/// Why a proposal is offered, as the code computed it.
fn reason(gathered: &Gathered, proposal: &Proposal) -> String {
    let candidate = &proposal.candidate;
    let mut parts = Vec::new();
    if candidate.fee == 0 {
        parts.push("סכום מדויק".to_owned());
    } else {
        parts.push(format!("תירשם עמלה {}", ltr(ils(candidate.fee))));
    }
    let parties: Vec<Option<&i64>> = candidate
        .rows
        .iter()
        .map(|row| gathered.row_party.get(row))
        .chain(
            candidate
                .lines
                .iter()
                .map(|line| gathered.line_party.get(line)),
        )
        .collect();
    if parties[0].is_some() && parties.iter().all(|party| *party == parties[0]) {
        parts.push("אותו צד".to_owned());
    }
    if candidate.lines.len() > 1 {
        let count = ltr(candidate.lines.len().to_string());
        parts.push(format!("{count} תנועות בספרים"));
    }
    if candidate.rows.len() > 1 {
        let count = ltr(candidate.rows.len().to_string());
        parts.push(format!("{count} שורות בדף"));
    }
    let gap = candidate
        .rows
        .iter()
        .filter_map(|id| gathered.rows.get(id))
        .flat_map(|row| {
            candidate.lines.iter().filter_map(|id| {
                let line = gathered.lines.get(id)?;
                Some((line.date - row.date).num_days().unsigned_abs())
            })
        })
        .max()
        .unwrap_or_default();
    if gap > 0 {
        parts.push(format!("פער ימים: {}", ltr(gap.to_string())));
    }
    if proposal.source == Source::Code {
        parts.push("אפשרות יחידה".to_owned());
    }
    parts.join(" · ")
}

/// The model may name a record by its code, which means nothing on the screen.
fn without_codes(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let Some(length) = rest[start..].find("]]") else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str("הפריט");
        rest = &rest[start + length + 2..];
    }
    out.push_str(rest);
    out
}

/// Each text as it is in the book beside what is sent for it.
fn sent_rows(rows: &[(String, String)]) -> Div {
    let cell = |text: &str| {
        div()
            .flex_1()
            .flex_basis(px(0.))
            .min_w(px(0.))
            .child(kit::fill(kit::para(t(text))))
    };
    let line = |here: &str, there: &str| {
        kit::row()
            .items_start()
            .gap(px(th::S_16))
            .py(px(th::S_4))
            .border_t_1()
            .border_color(th::line())
            .child(cell(here))
            .child(cell(there))
    };
    let head = kit::row()
        .gap(px(th::S_16))
        .child(div().flex_1().child(kit::strong(t("בספר"))))
        .child(div().flex_1().child(kit::strong(t("נשלח"))));
    div()
        .flex()
        .flex_col()
        .child(head)
        .children(rows.iter().map(|(here, there)| line(here, there)))
}

#[cfg(test)]
impl BankAi {
    /// The step, how many proposals and marks it holds, and where the focus is.
    pub fn state(&self, window: &Window) -> (&'static str, usize, usize, Option<&'static str>) {
        let (step, proposals, marked) = match &self.step {
            Step::Closed => ("closed", 0, 0),
            Step::Preview { .. } => ("preview", 0, 0),
            Step::Running { local, .. } => ("running", local.1.len(), 0),
            Step::Done(found) => ("done", found.proposals.len(), found.marked.len()),
        };
        let focus = if self.start_focus.is_focused(window) {
            Some("start")
        } else if self.action_focus.is_focused(window) {
            Some("action")
        } else {
            self.nav.focused(window).map(|_| "row")
        };
        (step, proposals, marked, focus)
    }

    pub fn running(&self) -> Option<Arc<Control>> {
        match &self.step {
            Step::Running { control, .. } => Some(control.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_code_is_not_shown_in_an_explanation() {
        assert_eq!(
            without_codes("אותו [[B12]] ושוב [[C3]]."),
            "אותו הפריט ושוב הפריט."
        );
        assert_eq!(without_codes("[[ לא נסגר"), "[[ לא נסגר");
    }
}
