//! יבוא נתונים: one screen over the steps of an import: pick a folder or a file, see what the
//! engine found in it, map the columns of a table, check against the book, run, and read the
//! report. Nothing is written before the run, and the run writes what the check previewed.
//! Refusals of the engine are shown as it words them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use auden_core::business::BusinessNumber;
use auden_core::import::{Digest, ImportBatch, Issue, Mapping, Section, Severity};
use auden_import::columns::{self, ColumnMapping, Detection, Entity, Field as Target, Options};
use auden_import::table::{self, Cell, DateOrder, Format, Sheet};
use auden_import::uniform::{self, Summary};
use auden_store::{
    BalanceRow, BookDb, BusinessDb, ImportTotals, Plan, RowAction, RunRecord, SectionCount,
    report_text, section_counts, section_name,
};
use chrono::Datelike;
use gpui::{
    AnyElement, Context, Div, Entity as View, Focusable, KeyDownEvent, PathPromptOptions,
    SharedString, Window, div, prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::ils;
use crate::field::Field;
use crate::kit::{self, Icon, MenuItem, Tone, Variant, t};
use crate::theme as th;

mod statement;

/// What the screen asks of the shell.
#[derive(Debug, Clone, Copy)]
pub enum Event {
    /// Back to the bank page.
    Bank,
}

/// The sample sources `AUDEN_DEMO=1` puts beside its registry.
pub const SAMPLE_FOLDER: &str = "uniform-sample";
pub const SAMPLE_TABLE: &str = "customers-sample.csv";
pub const SAMPLE_JOURNAL: &str = "journal-sample.csv";

const PREVIEW_ROWS: usize = 5;
const PREVIEW_COLUMNS: usize = 6;
const LISTED_ISSUES: usize = 8;
const LISTED_ROWS: usize = 50;
const STEPS: [&str; 5] = ["מקור", "זיהוי", "מיפוי", "בדיקה", "תוצאה"];

/// What was found in a chosen source.
enum Found {
    /// A folder of a uniform structure export.
    Export {
        summary: Summary,
        batch: Box<ImportBatch>,
        issues: Vec<Issue>,
    },
    /// A single table file.
    Table {
        format: Format,
        sheet: Arc<Sheet>,
        detection: Detection,
        draft: Draft,
    },
}

/// The mapping of a table as the user has it now.
#[derive(Clone)]
struct Draft {
    mapping: ColumnMapping,
    /// The columns in the order they are listed: those left open first.
    order: Vec<usize>,
    /// The saved template the mapping came from.
    template: Option<String>,
    /// The year of opening balances, when no column says it.
    year: Option<i32>,
}

impl Draft {
    fn new(mapping: ColumnMapping, template: Option<String>) -> Self {
        let mut order: Vec<usize> = (0..mapping.columns.len()).collect();
        order.sort_by_key(|&at| mapping.columns[at].field.is_some());
        Draft {
            mapping,
            order,
            template,
            year: None,
        }
    }

    /// Why the mapping cannot be checked yet.
    fn blocker(&self) -> Option<String> {
        let entity = self.mapping.entity;
        if matches!(entity, Entity::Bank | Entity::StockCount) {
            return Some(format!("{} אינם מיובאים במסך זה", entity.label()));
        }
        let missing = self.mapping.missing();
        (!missing.is_empty()).then(|| format!("חסר שיוך לשדות חובה: {}", missing.join(", ")))
    }
}

/// What the check found: everything a run needs and everything said before it.
struct Prepared {
    batch: ImportBatch,
    plan: Plan,
    /// Of the reader and of the book.
    issues: Vec<Issue>,
    /// The source rows behind each row of a table's batch.
    origins: BTreeMap<(Section, String), Vec<u32>>,
    /// The year the balance check falls back on.
    year: i32,
    table: bool,
    file: ImportTotals,
    book: ImportTotals,
}

impl Prepared {
    fn count(&self, severity: Severity) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.severity == severity)
            .count()
    }

    fn ready(&self) -> bool {
        self.count(Severity::Blocking) == 0 && self.plan.count(RowAction::Create) > 0
    }

    /// What the run button says it will do.
    fn action(&self) -> String {
        let added = self.plan.count(RowAction::Create);
        let mut sections: Vec<Section> = self
            .plan
            .rows
            .iter()
            .filter(|row| row.action == RowAction::Create)
            .map(|row| row.section)
            .filter(|&section| section != Section::CustomerAccount)
            .collect();
        sections.sort();
        sections.dedup();
        let (one, many) = match sections.as_slice() {
            [Section::Account] => ("חשבון אחד", "חשבונות"),
            [Section::Customer] => ("כרטיס אחד", "כרטיסים"),
            [Section::Item] => ("פריט אחד", "פריטים"),
            [Section::Opening] => ("יתרת פתיחה אחת", "יתרות פתיחה"),
            [Section::Entry] => ("תנועה אחת", "תנועות"),
            [Section::Document] => ("מסמך אחד", "מסמכים"),
            [Section::Receipt] => ("קבלה אחת", "קבלות"),
            _ => ("רשומה אחת", "רשומות"),
        };
        match added {
            0 => "אין מה לייבא".to_owned(),
            1 => format!("יבא {one}"),
            n => format!("יבא {} {many}", grouped(n)),
        }
    }
}

/// A finished run.
struct Done {
    record: RunRecord,
    counts: Vec<SectionCount>,
    balances: Option<Vec<BalanceRow>>,
    prepared: Prepared,
    /// The run is stored but its report could not be.
    unsaved: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Detection,
    Mapping,
}

enum State {
    /// Waiting for a source, with the refusal of the last one.
    Source(Option<String>),
    Reading(PathBuf),
    /// Looking at the source that was read, with the refusal of the last check.
    Reviewing(Step, Option<String>),
    Checking,
    Validation(Box<Prepared>, Option<String>),
    Running,
    Result(Box<Done>),
}

/// How far `AUDEN_DIALOG` asks to go by itself after reading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Mapping,
    Validation,
    Result,
}

fn open_book(db: &Path, book: &BusinessNumber) -> Result<BookDb, String> {
    BusinessDb::open(db)
        .and_then(|db| db.open_book(book))
        .map_err(|error| error.to_string())
}

fn read(path: &Path, db: &Path, book: &BusinessNumber) -> Result<Found, String> {
    if path.is_dir() {
        let reading = uniform::read(path).map_err(|error| error.to_string())?;
        return Ok(Found::Export {
            summary: reading.summary,
            batch: Box::new(reading.batch),
            issues: reading.issues,
        });
    }
    let workbook = table::read(path).map_err(|error| error.to_string())?;
    let sheet = columns::sheet_of(&workbook)
        .map_err(|error| error.to_string())?
        .clone();
    let detection = columns::detect(&sheet);
    let saved = match columns::signature(&sheet) {
        Some(signature) => open_book(db, book)?
            .import_template_for(&signature)
            .map_err(|error| error.to_string())?,
        None => None,
    };
    let saved = saved.and_then(|template| {
        let mapping = ColumnMapping::from_fields(&sheet, &template.mapping)?;
        Some(Draft::new(mapping, Some(template.name)))
    });
    let draft =
        saved.unwrap_or_else(|| Draft::new(ColumnMapping::propose(&sheet, detection.entity), None));
    Ok(Found::Table {
        format: workbook.format,
        sheet: Arc::new(sheet),
        detection,
        draft,
    })
}

/// What a check reads: a copy of the source, so that it can leave the UI thread.
enum Checked {
    Export {
        vat_number: String,
        year: i32,
        batch: Box<ImportBatch>,
        issues: Vec<Issue>,
    },
    Table(Arc<Sheet>, Box<Draft>),
}

/// Previews the source against the book. Stores nothing.
fn check(source: Checked, db: &Path, number: &BusinessNumber) -> Result<Prepared, String> {
    let book = open_book(db, number)?;
    let text = |error: auden_store::StoreError| error.to_string();
    let (batch, mut issues, origins, year, table) = match source {
        Checked::Export {
            vat_number,
            year,
            batch,
            issues,
        } => {
            if number.as_str() != vat_number {
                return Err(format!(
                    "מספר העוסק בקובץ ({}) אינו מספר העסק הפתוח ({})",
                    kit::ltr(vat_number),
                    kit::ltr(number.as_str())
                ));
            }
            (*batch, issues, BTreeMap::new(), year, false)
        }
        Checked::Table(sheet, draft) => {
            let mut fingerprint = Digest::default();
            fingerprint.add(&format!("{sheet:?}"));
            let options = Options {
                fingerprint: fingerprint.hex(),
                year: draft.year,
                vat_rate: book.vat_rate().map_err(text)?,
            };
            let built = draft
                .mapping
                .build(&sheet, &options)
                .map_err(|error| error.to_string())?;
            let openings = built.batch.openings.iter().map(|row| row.value.year);
            let entries = built.batch.entries.iter().map(|row| row.value.date.year());
            let year = openings
                .chain(entries)
                .min()
                .unwrap_or_else(|| chrono::Local::now().year());
            (built.batch, built.issues, built.origins, year, true)
        }
    };
    let plan = book
        .preview_import(&batch, &Mapping::default())
        .map_err(text)?;
    issues.extend(plan.issues.iter().cloned());
    Ok(Prepared {
        file: ImportTotals::of(&batch),
        book: book.import_book_totals(&batch, year).map_err(text)?,
        batch,
        plan,
        issues,
        origins,
        year,
        table,
    })
}

/// Runs the previewed plan and saves its report, the one `import show` prints.
fn execute(mut prepared: Prepared, db: &Path, number: &BusinessNumber) -> Result<Done, Refused> {
    let ran = open_book(db, number).and_then(|book| {
        let done = book
            .run_import(&prepared.batch, &Mapping::default(), &prepared.plan.token)
            .map_err(|error| error.to_string())?;
        Ok((book, done))
    });
    let (book, done) = match ran {
        Ok(ran) => ran,
        Err(refusal) => return Err(Refused(Box::new(prepared), refusal)),
    };
    // A table of cards or documents holds no balances to compare.
    let batch = &prepared.batch;
    let compare = !prepared.table || !batch.entries.is_empty() || !batch.openings.is_empty();
    let mut unsaved = None;
    let balances = compare
        .then(|| book.import_balances(batch, prepared.year))
        .and_then(|found| {
            found
                .map_err(|error| unsaved = Some(error.to_string()))
                .ok()
        });
    // The reader's complaints are already among the issues, ahead of the book's.
    let reader = prepared.issues.len() - prepared.plan.issues.len();
    prepared.issues.truncate(reader);
    prepared.issues.extend(done.plan.issues.iter().cloned());
    prepared.plan = done.plan;
    let report = report_text(
        &prepared.batch,
        &prepared.plan,
        &prepared.issues,
        balances.as_deref(),
    );
    let record = book
        .save_import_report(done.id, &report)
        .and_then(|()| book.import_report(done.id));
    let record = match record {
        Ok((record, _)) => record,
        Err(error) => {
            unsaved = Some(error.to_string());
            RunRecord {
                id: done.id,
                at: chrono::Local::now().to_rfc3339(),
                system: prepared.batch.source.system.clone(),
                fingerprint: prepared.batch.source.fingerprint.clone(),
                undone_at: None,
                added: prepared.plan.count(RowAction::Create) as _,
            }
        }
    };
    Ok(Done {
        record,
        counts: section_counts(&prepared.batch, &prepared.plan),
        balances,
        prepared,
        unsaved,
    })
}

/// A run that stored nothing: the check it came from, and why.
struct Refused(Box<Prepared>, String);

pub struct Import {
    /// A bank statement being taken in, shown instead of the steps.
    statement: Option<statement::Statement>,
    db: PathBuf,
    book: Option<BusinessNumber>,
    state: State,
    /// The source that was read, kept while the user goes back and forth.
    found: Option<(PathBuf, Found)>,
    template: View<Field>,
    /// What saving the template came to.
    saved: Option<Result<String, String>>,
    script: Option<Script>,
    /// Counts the background jobs, so that a slow one cannot replace a newer choice.
    generation: u64,
    /// The focus goes to the step's first control once it is drawn.
    landing: bool,
    /// Escape was pressed once on a table that was read.
    leaving: bool,
}

impl gpui::EventEmitter<Event> for Import {}

impl Import {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let template = cx.new(|cx| Field::new(false, cx));
        cx.observe(&template, |_, _, cx| cx.notify()).detach();
        Import {
            statement: None,
            db,
            book: book.and_then(|number| number.parse().ok()),
            state: State::Source(None),
            found: None,
            template,
            saved: None,
            script: None,
            generation: 0,
            landing: false,
            leaving: false,
        }
    }

    /// A source read for one business means nothing for another.
    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book.and_then(|number| number.parse().ok());
        self.restart(cx);
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.statement = None;
        self.state = State::Source(None);
        self.found = None;
        self.saved = None;
        self.landing = true;
        self.leaving = false;
        cx.notify();
    }

    pub fn take_land(&mut self) -> bool {
        std::mem::take(&mut self.landing)
    }

    /// The step's main action: next, check or import.
    fn advance(&mut self, cx: &mut Context<Self>) {
        match &self.state {
            State::Reviewing(Step::Detection, _)
                if matches!(self.found, Some((_, Found::Table { .. }))) =>
            {
                self.go(State::Reviewing(Step::Mapping, None), cx)
            }
            State::Reviewing(..) => {
                let blocked = matches!(
                    &self.found,
                    Some((_, Found::Table { draft, .. })) if draft.blocker().is_some()
                );
                if !blocked {
                    self.validate(cx);
                }
            }
            State::Validation(..) => self.run(cx),
            _ => {}
        }
    }

    fn step_back(&mut self, step: Step, cx: &mut Context<Self>) {
        self.script = None;
        self.go(State::Reviewing(step, None), cx);
    }

    /// Ctrl+Enter is the step's main action; Enter in the template's name saves it.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.statement.is_some() {
            return self.statement_key(event, window, cx);
        }
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                self.advance(cx);
                true
            }
            Some(FormKey::Next) if self.template.focus_handle(cx).is_focused(window) => {
                self.save_template(cx);
                true
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// One step back. Leaving a table that was read drops its mapping, so it asks twice.
    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.statement.is_some() {
            return self.statement_escape(event, cx);
        }
        if !doc_new::is_escape(event) {
            return;
        }
        match &self.state {
            State::Validation(..) => self.step_back(self.review_step(), cx),
            State::Reviewing(Step::Mapping, _) => self.step_back(Step::Detection, cx),
            State::Reviewing(Step::Detection, _)
                if !self.leaving && matches!(self.found, Some((_, Found::Table { .. }))) =>
            {
                self.leaving = true;
                cx.notify();
            }
            State::Reviewing(Step::Detection, _) | State::Result(_) => self.restart(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn go(&mut self, state: State, cx: &mut Context<Self>) {
        self.landing = true;
        self.leaving = false;
        self.state = state;
        cx.notify();
    }

    /// The states `AUDEN_DIALOG` can ask for, over the demo's sample files.
    pub fn script(&mut self, dialog: &str, cx: &mut Context<Self>) {
        if matches!(dialog, "bank-preview" | "bank-duplicates" | "bank-refusal") {
            return self.script_statement(dialog, cx);
        }
        let (name, script) = match dialog {
            "folder" => (SAMPLE_FOLDER, None),
            "table" => (SAMPLE_TABLE, None),
            "mapping" => (SAMPLE_TABLE, Some(Script::Mapping)),
            "validation" => (SAMPLE_TABLE, Some(Script::Validation)),
            "result" => (SAMPLE_TABLE, Some(Script::Result)),
            "journal-validation" => (SAMPLE_JOURNAL, Some(Script::Validation)),
            "journal-result" => (SAMPLE_JOURNAL, Some(Script::Result)),
            _ => return,
        };
        let folder = self.db.parent().unwrap_or(Path::new(""));
        let path = folder.join(name);
        self.script = script;
        self.open(path, cx);
    }

    /// Runs `job` off the UI thread and hands its outcome to `then`, unless a newer one started.
    fn background<T: Send + 'static>(
        &mut self,
        job: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        let job = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            // The view is gone only when the window closed.
            let _ = view.update(cx, |view, cx| {
                if view.generation == generation {
                    view.landing = true;
                    then(view, outcome, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads `path` and shows what is in it.
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(book) = self.book.clone() else {
            return;
        };
        self.found = None;
        self.saved = None;
        self.go(State::Reading(path.clone()), cx);
        let (db, source) = (self.db.clone(), path.clone());
        self.background(
            move || read(&source, &db, &book),
            move |view, found, cx| match found {
                Ok(found) => {
                    view.found = Some((path, found));
                    view.state = State::Reviewing(Step::Detection, None);
                    match view.script {
                        Some(Script::Mapping) => view.state = State::Reviewing(Step::Mapping, None),
                        Some(_) => view.validate(cx),
                        None => {}
                    }
                }
                Err(refusal) => view.state = State::Source(Some(refusal)),
            },
            cx,
        );
    }

    fn choose(&mut self, folder: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(t(if folder {
                "בחירת תיקיית הייצוא"
            } else {
                "בחירת קובץ לייבוא"
            })),
        });
        cx.spawn(async move |view, cx| {
            let outcome = match chosen.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => Ok(paths.remove(0)),
                // The user closed the dialog.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => Err(format!("לא ניתן לפתוח את חלון הבחירה: {error}")),
            };
            let _ = view.update(cx, |view, cx| match outcome {
                Ok(path) => view.open(path, cx),
                Err(refusal) => view.go(State::Source(Some(refusal)), cx),
            });
        })
        .detach();
    }

    /// The step a check starts from and returns to.
    fn review_step(&self) -> Step {
        match &self.found {
            Some((_, Found::Table { .. })) => Step::Mapping,
            _ => Step::Detection,
        }
    }

    fn validate(&mut self, cx: &mut Context<Self>) {
        let (Some(book), Some((_, found))) = (self.book.clone(), &self.found) else {
            return;
        };
        let source = match found {
            Found::Export {
                summary,
                batch,
                issues,
            } => Checked::Export {
                vat_number: summary.vat_number.clone(),
                year: summary.year,
                batch: batch.clone(),
                issues: issues.clone(),
            },
            Found::Table { sheet, draft, .. } => {
                Checked::Table(sheet.clone(), Box::new(draft.clone()))
            }
        };
        let (db, back) = (self.db.clone(), self.review_step());
        self.go(State::Checking, cx);
        self.background(
            move || check(source, &db, &book),
            move |view, prepared, cx| match prepared {
                Ok(prepared) => {
                    view.state = State::Validation(Box::new(prepared), None);
                    if view.script == Some(Script::Result) {
                        view.run(cx);
                    }
                }
                Err(refusal) => view.state = State::Reviewing(back, Some(refusal)),
            },
            cx,
        );
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(book) = self.book.clone() else {
            return;
        };
        if !matches!(&self.state, State::Validation(prepared, _) if prepared.ready()) {
            return;
        }
        let State::Validation(prepared, _) = std::mem::replace(&mut self.state, State::Running)
        else {
            return;
        };
        cx.notify();
        let db = self.db.clone();
        self.background(
            move || execute(*prepared, &db, &book),
            |view, outcome, _| {
                view.state = match outcome {
                    Ok(done) => State::Result(Box::new(done)),
                    Err(Refused(prepared, refusal)) => State::Validation(prepared, Some(refusal)),
                };
            },
            cx,
        );
    }

    /// Changes the mapping of the table that was read.
    fn edit(&mut self, change: impl FnOnce(&Sheet, &mut Draft), cx: &mut Context<Self>) {
        if let Some((_, Found::Table { sheet, draft, .. })) = &mut self.found {
            change(sheet, draft);
            self.saved = None;
            cx.notify();
        }
    }

    fn save_template(&mut self, cx: &mut Context<Self>) {
        let name = self.template.read(cx).text().trim().to_owned();
        let (Some(book), Some((_, Found::Table { sheet, draft, .. }))) =
            (&self.book, &mut self.found)
        else {
            return;
        };
        let Some(signature) = columns::signature(sheet) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let fields = draft.mapping.to_fields(sheet);
        let outcome = open_book(&self.db, book).and_then(|book| {
            book.save_import_template(&name, &signature, &fields)
                .map_err(|error| error.to_string())
        });
        self.saved = Some(match outcome {
            Ok(()) => {
                draft.template = Some(name.clone());
                Ok(name)
            }
            Err(refusal) => Err(refusal),
        });
        cx.notify();
    }

    /// The menu opens the steps of an import, not a statement left over from the bank page.
    pub fn show_steps(&mut self, cx: &mut Context<Self>) {
        self.statement = None;
        cx.notify();
    }

    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.statement.is_some() {
            return self.statement_actions(cx);
        }
        let other = |cx: &mut Context<Self>| {
            kit::button("import-other", t("בחירת מקור אחר"), Variant::Standard)
                .on_click(cx.listener(|this, _, _, cx| this.restart(cx)))
                .into_any_element()
        };
        let back = |step: Step, cx: &mut Context<Self>| {
            kit::button("import-back", t("חזרה"), Variant::Standard)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.script = None;
                    this.go(State::Reviewing(step, None), cx);
                }))
                .into_any_element()
        };
        let next = |label: &str, allowed: bool| {
            if allowed {
                kit::button("import-next", t(label), Variant::Primary)
            } else {
                kit::disabled_button("import-next", t(label))
            }
        };
        let buttons = match &self.state {
            State::Source(_) | State::Reading(_) | State::Checking | State::Running => return None,
            State::Reviewing(step, _) => match (step, &self.found) {
                (Step::Detection, Some((_, Found::Table { .. }))) => vec![
                    next("המשך למיפוי", true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.go(State::Reviewing(Step::Mapping, None), cx)
                        }))
                        .into_any_element(),
                    other(cx),
                ],
                (step, found) => {
                    let allowed = match found {
                        Some((_, Found::Table { draft, .. })) => draft.blocker().is_none(),
                        _ => true,
                    };
                    let check = next("בדיקה מול הספר", allowed)
                        .when(allowed, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.validate(cx)))
                        })
                        .into_any_element();
                    let second = match step {
                        Step::Mapping => back(Step::Detection, cx),
                        Step::Detection => other(cx),
                    };
                    vec![check, second]
                }
            },
            State::Validation(prepared, _) => {
                let ready = prepared.ready();
                let run = next(&prepared.action(), ready)
                    .when(ready, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.run(cx)))
                    })
                    .into_any_element();
                vec![run, back(self.review_step(), cx)]
            }
            State::Result(_) => vec![other(cx)],
        };
        Some(
            kit::row()
                .gap(px(th::S_8))
                .children(buttons)
                .into_any_element(),
        )
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            let why = "ייבוא נעשה לתוך עסק, ואף עסק לא פתוח";
            return kit::groups().child(kit::no_business(Icon::Book, why));
        }
        if self.statement.is_some() {
            return self.statement_body(cx);
        }
        let step = match &self.state {
            State::Source(_) | State::Reading(_) => 0,
            State::Reviewing(Step::Detection, _) => 1,
            State::Reviewing(Step::Mapping, _) => 2,
            State::Checking | State::Validation(..) | State::Running => 3,
            State::Result(_) => 4,
        };
        let leaving = self.leaving.then(|| {
            let what = t("לחיצה נוספת על Esc תחזור לבחירת מקור");
            kit::banner(Tone::Warn, t("המקור שנקרא יוסר"), Some(what))
        });
        let body = kit::groups().child(steps(step)).children(leaving);
        let page = match &self.state {
            State::Source(refusal) => body
                .children(refusal.as_ref().map(|refusal| {
                    kit::banner(Tone::Bad, t("אי אפשר לייבא מהמקור הזה"), Some(t(refusal)))
                }))
                .child(source_card(cx)),
            State::Reading(path) => {
                body.child(kit::busy("קוראים את המקור…", Some(file_name(path))))
            }
            State::Checking => body.child(kit::busy("בודקים מול הספר…", None)),
            State::Running => body.child(kit::busy("מייבאים…", None)),
            State::Reviewing(step, refusal) => {
                let body = body.children(refusal.as_ref().map(|refusal| {
                    kit::banner(Tone::Bad, t("הבדיקה לא הושלמה"), Some(t(refusal)))
                }));
                match (step, &self.found) {
                    (
                        _,
                        Some((
                            path,
                            Found::Export {
                                summary,
                                batch,
                                issues,
                            },
                        )),
                    ) => body.children(export_groups(path, summary, batch, issues)),
                    (
                        Step::Detection,
                        Some((
                            path,
                            Found::Table {
                                format,
                                sheet,
                                detection,
                                ..
                            },
                        )),
                    ) => body.children(table_groups(path, *format, sheet, detection)),
                    (Step::Mapping, Some((_, Found::Table { sheet, draft, .. }))) => {
                        body.children(self.mapping_groups(sheet, draft, cx))
                    }
                    (_, None) => body,
                }
            }
            State::Validation(prepared, refusal) => body
                .children(refusal.as_ref().map(|refusal| {
                    kit::banner(
                        Tone::Bad,
                        t("הייבוא לא בוצע ודבר לא נשמר"),
                        Some(t(refusal)),
                    )
                }))
                .children(validation_groups(prepared)),
            State::Result(done) => body.children(result_groups(done)),
        };
        page.child(kit::note(t("Ctrl+Enter לשלב הבא, Esc חזרה")))
    }

    fn mapping_groups(&self, sheet: &Sheet, draft: &Draft, cx: &mut Context<Self>) -> Vec<Div> {
        let mapping = &draft.mapping;
        let view = cx.entity();
        let entity = mapping.entity;
        let kind = picker(
            &view,
            "import-entity",
            Entity::ALL.map(|e| t(e.label())),
            Entity::ALL.iter().position(|&e| e == entity).unwrap_or(0),
            |at, sheet, draft| {
                *draft = Draft::new(ColumnMapping::propose(sheet, Entity::ALL[at]), None);
            },
        );
        let template = draft
            .template
            .as_ref()
            .map(|name| t(&format!("לפי התבנית {name}")));
        let mut decisions = vec![kit::setting(t("סוג הנתונים")).sub(template).end(kind)];
        if mapping.column(Target::Debit).is_some() || mapping.column(Target::Amount).is_some() {
            let direction = picker(
                &view,
                "import-direction",
                [t("כפי שכתוב בקובץ"), t("הפוך")],
                usize::from(mapping.reversed),
                |at, _, draft| draft.mapping.reversed = at == 1,
            );
            decisions.push(kit::setting(t("כיוון חובה וזכות")).end(direction));
        }
        for (at, column) in mapping.columns.iter().enumerate() {
            if !matches!(column.field, Some(Target::Date | Target::DueDate)) {
                continue;
            }
            let orders = [None, Some(DateOrder::DayFirst), Some(DateOrder::MonthFirst)];
            let chosen = mapping.date_orders.get(&at).copied();
            let order = picker(
                &view,
                format!("import-date-{at}"),
                [t("לפי הערכים"), t("יום/חודש/שנה"), t("חודש/יום/שנה")],
                orders.iter().position(|&o| o == chosen).unwrap_or(0),
                move |choice, _, draft| match orders[choice] {
                    Some(order) => {
                        draft.mapping.date_orders.insert(at, order);
                    }
                    None => {
                        draft.mapping.date_orders.remove(&at);
                    }
                },
            );
            let title = t(&format!("תבנית התאריך בעמודה {}", column.header));
            decisions.push(kit::setting(title).end(order));
        }
        if entity == Entity::Openings && mapping.column(Target::Year).is_none() {
            let now = chrono::Local::now().year();
            let years = [None, Some(now - 2), Some(now - 1), Some(now)];
            let labels = years.map(|y| y.map_or_else(|| t("לא נבחרה"), |y| data(&y.to_string())));
            let year = picker(
                &view,
                "import-year",
                labels,
                years.iter().position(|&y| y == draft.year).unwrap_or(0),
                move |at, _, draft| draft.year = years[at],
            );
            decisions.push(kit::setting(t("שנת יתרות הפתיחה")).end(year));
        }

        let rows = draft
            .order
            .iter()
            .map(|&at| column_row(&view, sheet, mapping, at))
            .collect();
        let columns = kit::group(t("שיוך העמודות"))
            .children(
                draft
                    .blocker()
                    .map(|why| kit::banner(Tone::Warn, t("עוד אי אפשר לבדוק"), Some(t(&why)))),
            )
            .child(kit::table(
                vec![t("עמודה בקובץ"), t("דוגמה"), t("מצב"), "".into()],
                &[1.3, 1.6, 1., 1.6],
                &[],
                rows,
            ))
            .children(mapping.rules(sheet).iter().map(|rule| kit::note(t(rule))));

        let named = !self.template.read(cx).text().trim().is_empty();
        let has_header = sheet.header.is_some();
        let save = if named && has_header {
            kit::button("import-template-save", t("שמירת תבנית"), Variant::Standard)
                .on_click(cx.listener(|this, _, _, cx| this.save_template(cx)))
        } else {
            kit::disabled_button("import-template-save", t("שמירת תבנית"))
        };
        let control = kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(div().w(px(200.)).child(self.template.clone()))
            .child(save);
        let about = if has_header {
            "קובץ עם אותן כותרות ימופה כך בפעם הבאה"
        } else {
            "בקובץ אין שורת כותרות, ולכן אי אפשר לשמור לו תבנית"
        };
        let template = kit::group(t("שמירה כתבנית"))
            .child(kit::stack(vec![
                kit::setting(t("שם התבנית")).sub(t(about)).end(control),
            ]))
            .children(self.saved.as_ref().map(|saved| match saved {
                Ok(name) => kit::saved(t(&format!("התבנית {name} נשמרה")), None),
                Err(refusal) => kit::banner(Tone::Bad, t("התבנית לא נשמרה"), Some(t(refusal))),
            }));
        vec![
            kit::group(t("הגדרות הקובץ")).child(kit::stack(decisions)),
            columns,
            template,
        ]
    }
}

/// A combo that changes the mapping draft.
fn picker(
    view: &View<Import>,
    id: impl Into<SharedString>,
    labels: impl IntoIterator<Item = SharedString>,
    selected: usize,
    apply: impl Fn(usize, &Sheet, &mut Draft) + 'static,
) -> Div {
    let view = view.clone();
    kit::combo(id, kit::choices(labels), selected, move |at, _, cx| {
        view.update(cx, |this, cx| {
            this.edit(|sheet, draft| apply(at, sheet, draft), cx)
        });
    })
}

/// One column of the table: its name, a value of it, its state and the field it goes to.
fn column_row(
    view: &View<Import>,
    sheet: &Sheet,
    mapping: &ColumnMapping,
    at: usize,
) -> Vec<AnyElement> {
    let column = &mapping.columns[at];
    let example = sheet
        .rows
        .iter()
        .filter_map(|row| row.cells.get(at))
        .find(|cell| **cell != Cell::Empty);
    let state = match column.field {
        Some(_) => kit::status(t("ממופה"), Tone::Ok),
        None if column.candidates.is_empty() => kit::status(t("פתוח"), Tone::Neutral),
        None => kit::status(t("פתוח, יש הצעה"), Tone::Accent),
    };
    // The candidates of the engine come first, then every other field of this kind of table.
    let others = mapping
        .entity
        .fields()
        .filter(|field| !column.candidates.contains(field));
    let targets: Vec<Option<Target>> = std::iter::once(None)
        .chain(column.candidates.iter().copied().chain(others).map(Some))
        .collect();
    let items = targets
        .iter()
        .map(|target| match target {
            None => MenuItem::new(t("ללא שיוך")),
            Some(field) => MenuItem::new(t(field.label()))
                .sub(column.candidates.contains(field).then(|| t("הצעה"))),
        })
        .collect();
    let selected = targets.iter().position(|&f| f == column.field).unwrap_or(0);
    let view = view.clone();
    let choice = kit::combo(
        format!("import-field-{at}"),
        items,
        selected,
        move |choice, _, cx| {
            let target = targets[choice];
            view.update(cx, |this, cx| {
                this.edit(|_, draft| draft.mapping.set(at, target), cx)
            });
        },
    );
    vec![
        cell(data(&column.header)),
        example.map_or_else(|| cell(t("ריק")), preview_cell),
        state.into_any_element(),
        choice.into_any_element(),
    ]
}

/// `1240` as `1,240`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn money(agorot: i128) -> SharedString {
    i64::try_from(agorot).map_or_else(|_| "?".into(), |a| kit::ltr(ils(a)).into())
}

fn number_cell(number: usize) -> AnyElement {
    cell(data(&grouped(number)))
}

/// The money of the source next to what the book holds over the same years.
fn totals_group(prepared: &Prepared) -> Option<Div> {
    let (file, book) = (&prepared.file, &prepared.book);
    let rows: Vec<_> = [
        ("יתרות פתיחה, חובה", file.opening_debit, book.opening_debit),
        (
            "יתרות פתיחה, זכות",
            file.opening_credit,
            book.opening_credit,
        ),
        ("תנועות יומן", file.movements, book.movements),
        ("מסמכים", file.documents, book.documents),
        ("קבלות", file.receipts, book.receipts),
    ]
    .into_iter()
    .filter(|&(_, file, _)| file != 0)
    .map(|(name, file, book)| vec![cell(t(name)), cell(money(file)), cell(money(book))])
    .collect();
    (!rows.is_empty()).then(|| {
        kit::group(t("סכומים: הקובץ מול הספר")).child(kit::table(
            vec![t("סכום"), t("בקובץ"), t("בספר היום")],
            &[2., 1.5, 1.5],
            &[1, 2],
            rows,
        ))
    })
}

fn counts_group(counts: &[SectionCount], done: bool) -> Div {
    let rows = counts
        .iter()
        .map(|count| {
            vec![
                cell(t(section_name(count.section))),
                number_cell(count.read),
                number_cell(count.added),
                number_cell(count.skipped),
                number_cell(count.rejected()),
            ]
        })
        .collect();
    let (title, added, skipped, rejected) = if done {
        ("מה יובא", "נוספו", "דולגו", "נדחו")
    } else {
        ("מה ייכנס לספר", "יתווספו", "כבר קיימות", "לא ייובאו")
    };
    kit::group(t(title)).child(kit::table(
        vec![t("ישות"), t("נקראו"), t(added), t(skipped), t(rejected)],
        &[2., 1., 1., 1., 1.],
        &[1, 2, 3, 4],
        rows,
    ))
}

/// The rows that will not be stored as they are, or that need a look, with the reason of each.
fn exceptions_group(prepared: &Prepared) -> Option<Div> {
    let rank = |severity| match severity {
        Severity::Blocking => 0,
        Severity::Difference => 1,
        Severity::Duplicate => 2,
        Severity::Warning => 3,
    };
    let mut ordered: Vec<&Issue> = prepared.issues.iter().collect();
    if ordered.is_empty() {
        return None;
    }
    ordered.sort_by_key(|issue| rank(issue.severity));
    let rows = ordered
        .iter()
        .take(LISTED_ROWS)
        .map(|issue| {
            let (tone, kind) = match issue.severity {
                Severity::Blocking => (Tone::Bad, "חוסמת"),
                Severity::Difference => (Tone::Warn, "שונה"),
                Severity::Duplicate => (Tone::Neutral, "כפולה"),
                Severity::Warning => (Tone::Warn, "לבדיקה"),
            };
            kit::row()
                .items_start()
                .gap(px(th::S_16))
                .px(px(th::S_16))
                .py(px(th::S_8))
                .child(
                    div()
                        .w(px(96.))
                        .flex_none()
                        .child(kit::status(t(kind), tone)),
                )
                .child(
                    kit::col()
                        .flex_1()
                        .min_w(px(0.))
                        .child(kit::fill(
                            kit::para(t(&issue.message)).text_color(th::ink()),
                        ))
                        .child(kit::fill(kit::small(location(prepared, issue)))),
                )
        })
        .collect();
    let more = ordered.len().saturating_sub(LISTED_ROWS);
    Some(
        kit::group(t("שורות חריגות"))
            .child(kit::stack(rows))
            .children((more > 0).then(|| kit::note(t(&format!("ועוד {} שורות", grouped(more)))))),
    )
}

/// Where in the source an issue is.
fn location(prepared: &Prepared, issue: &Issue) -> SharedString {
    let rows = prepared.origins.get(&(issue.section, issue.key.clone()));
    let rows = match (issue.key.strip_prefix("row "), rows) {
        (Some(row), _) => row.to_owned(),
        (None, Some(rows)) => {
            let numbers: Vec<String> = rows.iter().take(5).map(u32::to_string).collect();
            numbers.join(", ")
        }
        (None, None) => {
            let name = section_name(issue.section);
            return t(&format!("{name} · {}", kit::ltr(&issue.key)));
        }
    };
    t(&format!(
        "{} · שורה {} בקובץ",
        section_name(issue.section),
        kit::ltr(rows)
    ))
}

fn validation_groups(prepared: &Prepared) -> Vec<Div> {
    let blocking = prepared.count(Severity::Blocking);
    let verdict = if blocking > 0 {
        kit::banner(
            Tone::Bad,
            t(&format!("{} בעיות חוסמות את הייבוא", grouped(blocking))),
            Some(t("יש לתקן את המקור או את המיפוי ולבדוק שוב. דבר לא נשמר.")),
        )
    } else if !prepared.ready() {
        kit::banner(
            Tone::Neutral,
            t("אין מה להוסיף"),
            Some(t("כל השורות כבר נמצאות בספר או שלא ייובאו.")),
        )
    } else {
        kit::banner(
            Tone::Ok,
            t("הבדיקות עברו"),
            Some(t("דבר עוד לא נשמר. הייבוא יבצע בדיוק את מה שמוצג כאן.")),
        )
    };
    let counts = section_counts(&prepared.batch, &prepared.plan);
    let mut groups = vec![verdict];
    groups.extend(totals_group(prepared));
    groups.push(counts_group(&counts, false));
    groups.extend(exceptions_group(prepared));
    groups
}

fn balances_group(rows: &[BalanceRow]) -> Div {
    let wrong = rows.iter().filter(|row| !row.matches()).count();
    let verdict = if wrong == 0 {
        let all = format!("כל {} החשבונות תואמים למקור", grouped(rows.len()));
        kit::banner(Tone::Ok, t(&all), None)
    } else {
        let some = format!("{} חשבונות אינם תואמים למקור", grouped(wrong));
        kit::banner(Tone::Warn, t(&some), None)
    };
    let mut ordered: Vec<&BalanceRow> = rows.iter().collect();
    ordered.sort_by_key(|row| row.matches());
    let lines = ordered
        .iter()
        .take(LISTED_ROWS)
        .map(|row| {
            let state = if row.matches() {
                kit::status(t("תואם"), Tone::Ok)
            } else {
                kit::status(t("לא תואם"), Tone::Bad)
            };
            vec![
                cell(data(&row.code.to_string())),
                cell(money(row.source)),
                cell(row.book.map_or_else(|| t("חסר"), |b| money(b.into()))),
                state.into_any_element(),
            ]
        })
        .collect();
    let more = rows.len().saturating_sub(LISTED_ROWS);
    kit::group(t("מאזן בוחן מול המקור"))
        .child(verdict)
        .child(kit::table(
            vec![t("חשבון"), t("במקור"), t("בספר"), t("התאמה")],
            &[1., 1.5, 1.5, 1.],
            &[1, 2],
            lines,
        ))
        .children((more > 0).then(|| kit::note(t(&format!("ועוד {} חשבונות", grouped(more))))))
}

fn result_groups(done: &Done) -> Vec<Div> {
    let record = &done.record;
    let at = chrono::DateTime::parse_from_rfc3339(&record.at).map_or_else(
        |_| record.at.clone(),
        |at| at.format("%d/%m/%Y %H:%M").to_string(),
    );
    let added = done.prepared.plan.count(RowAction::Create);
    let head = kit::banner(
        Tone::Ok,
        t(&format!(
            "ריצת ייבוא {} הושלמה, נוספו {}",
            record.id,
            grouped(added)
        )),
        Some(t(&format!(
            "{} · {}",
            kit::ltr(at),
            match record.system.as_str() {
                "table" => "קובץ טבלה".to_owned(),
                other => kit::ltr(other),
            }
        ))),
    );
    let mut groups = vec![head];
    groups.extend(
        done.unsaved
            .as_ref()
            .map(|why| kit::banner(Tone::Warn, t("הנתונים נשמרו אבל הדוח לא"), Some(t(why)))),
    );
    groups.push(counts_group(&done.counts, true));
    groups.extend(done.balances.as_deref().map(balances_group));
    groups.extend(exceptions_group(&done.prepared));
    groups
}

/// The five steps, the current one marked.
fn steps(current: usize) -> Div {
    kit::row()
        .items_center()
        .gap(px(th::S_20))
        .children(STEPS.into_iter().enumerate().map(|(i, name)| {
            let word = kit::small(t(name));
            let word = if i == current {
                word.text_color(th::ink())
                    .font_weight(gpui::FontWeight::BOLD)
            } else {
                word
            };
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(th::S_4))
                .child(word)
                .child(
                    div()
                        .w(px(28.))
                        .h(px(3.))
                        .rounded(px(2.))
                        .bg(if i == current {
                            th::signal()
                        } else {
                            th::line()
                        }),
                )
        }))
}

fn source_card(cx: &mut Context<Import>) -> Div {
    let file = kit::button("import-file", t("בחירת קובץ"), Variant::Primary)
        .on_click(cx.listener(|this, _, _, cx| this.choose(false, cx)));
    let folder = kit::button("import-folder", t("בחירת תיקייה"), Variant::Standard)
        .on_click(cx.listener(|this, _, _, cx| this.choose(true, cx)));
    kit::stack(vec![
        kit::setting(t("קובץ טבלה"))
            .icon(Icon::Page)
            .sub(t(
                "קובץ xls, xlsx או טקסט מופרד: כרטיסים, פריטים, תנועות ועוד",
            ))
            .end(file),
        kit::setting(t("תיקיית מבנה אחיד"))
            .icon(Icon::Book)
            .sub(t("תיקייה עם INI.TXT ו-BKMVDATA.TXT מתוכנה אחרת"))
            .end(folder),
    ])
}

fn file_name(path: &Path) -> SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str());
    data(&name.to_string_lossy())
}

/// A value of the source in its own direction.
fn data(text: &str) -> SharedString {
    if text.chars().any(|c| ('א'..='ת').contains(&c)) {
        t(text)
    } else {
        kit::ltr(text).into()
    }
}

fn fact(label: &str, value: SharedString) -> Div {
    kit::setting(t(label)).end(kit::value(value))
}

/// A value of the source. A typed date is shown like every other date; text stays as written.
fn preview_cell(value: &Cell) -> AnyElement {
    match value {
        Cell::Date(date) => kit::date(*date).into_any_element(),
        other => cell(data(&other.text())),
    }
}

fn cell(value: SharedString) -> AnyElement {
    div().child(value).into_any_element()
}

fn export_groups(
    path: &Path,
    summary: &Summary,
    batch: &ImportBatch,
    issues: &[Issue],
) -> Vec<Div> {
    let business = match summary.business_name.as_str() {
        "" => data(&summary.vat_number),
        name => t(&format!("{name} · {}", kit::ltr(&summary.vat_number))),
    };
    let found = kit::stack(vec![
        fact("מקור", file_name(path)),
        fact("מבנה", t("מבנה אחיד 1.31")),
        fact("עסק", business),
        fact("שנים", data(&summary.year.to_string())),
    ]);
    let counts = summary
        .records
        .iter()
        .map(|&(code, count)| {
            vec![
                cell(t(record_name(code))),
                cell(data(code)),
                cell(data(&count.to_string())),
            ]
        })
        .collect();
    let mut groups = vec![
        kit::group(t("מה נמצא")).child(found),
        kit::group(t("רשומות")).child(kit::table(
            vec![t("סוג"), t("רשומה"), t("כמות")],
            &[3., 1., 1.],
            &[2],
            counts,
        )),
    ];
    let accounts: Vec<_> = batch
        .accounts
        .iter()
        .take(PREVIEW_ROWS)
        .map(|row| {
            vec![
                cell(data(&row.value.code.to_string())),
                cell(data(&row.value.name)),
                cell(t(row.value.kind.label())),
            ]
        })
        .collect();
    if !accounts.is_empty() {
        groups.push(
            kit::group(t("החשבונות הראשונים כפי שייקראו")).child(kit::table(
                vec![t("קוד"), t("שם"), t("סוג")],
                &[1., 3., 1.5],
                &[],
                accounts,
            )),
        );
    }
    groups.extend(issue_group(issues));
    groups
}

fn record_name(code: &str) -> &'static str {
    match code {
        "C100" => "כותרות מסמכים",
        "D110" => "שורות מסמכים",
        "D120" => "שורות תקבולים",
        "B100" => "תנועות יומן",
        "B110" => "חשבונות",
        "M100" => "פריטים",
        _ => "רשומות אחרות",
    }
}

/// What the reader itself complained about, worst first.
fn issue_group(issues: &[Issue]) -> Option<Div> {
    if issues.is_empty() {
        return None;
    }
    let mut ordered: Vec<&Issue> = issues.iter().collect();
    ordered.sort_by_key(|issue| issue.severity != Severity::Blocking);
    let banners = ordered.iter().take(LISTED_ISSUES).map(|issue| {
        let (tone, kind) = match issue.severity {
            Severity::Blocking => (Tone::Bad, "חוסם"),
            _ => (Tone::Warn, "לתשומת לב"),
        };
        kit::banner(tone, t(kind), Some(t(&issue.message)))
    });
    let more = issues.len().saturating_sub(LISTED_ISSUES);
    Some(
        kit::group(t("הערות הקריאה"))
            .children(banners)
            .children((more > 0).then(|| kit::note(t(&format!("ועוד {more} הערות"))))),
    )
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::Xls => "Excel (xls)",
        Format::Xlsx => "Excel (xlsx)",
        Format::Delimited { .. } => "טקסט מופרד",
    }
}

fn table_groups(path: &Path, format: Format, sheet: &Sheet, detection: &Detection) -> Vec<Div> {
    let width = sheet
        .rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0)
        .max(sheet.columns.len());
    let mut facts = vec![
        fact("מקור", file_name(path)),
        fact("מבנה", t(format_name(format))),
    ];
    if !sheet.name.is_empty() {
        facts.push(fact("גיליון", data(&sheet.name)));
    }
    facts.push(fact("שורות", data(&sheet.rows.len().to_string())));
    facts.push(fact("עמודות", data(&width.to_string())));

    let tone = match detection.confidence {
        80.. => Tone::Ok,
        50.. => Tone::Accent,
        _ => Tone::Warn,
    };
    let entity = kit::banner(
        tone,
        t(&format!(
            "{} · ביטחון {}",
            detection.entity.label(),
            kit::ltr(format!("{}%", detection.confidence))
        )),
        Some(t(&detection.reason)),
    );

    let shown = width.min(PREVIEW_COLUMNS);
    let headers = (0..shown)
        .map(|at| match sheet.columns.get(at) {
            Some(name) if !name.trim().is_empty() => data(name.trim()),
            _ => t(&format!("עמודה {}", at + 1)),
        })
        .collect();
    let rows: Vec<Vec<AnyElement>> = sheet
        .rows
        .iter()
        .take(PREVIEW_ROWS)
        .map(|row| {
            (0..shown)
                .map(|at| preview_cell(row.cells.get(at).unwrap_or(&Cell::Empty)))
                .collect()
        })
        .collect();
    let hidden = width - shown;
    // A column whose every value reads as a number or a date is aligned as one.
    let figures: Vec<usize> = (0..shown)
        .filter(|&at| {
            let mut values = sheet
                .rows
                .iter()
                .take(PREVIEW_ROWS)
                .filter_map(|row| row.cells.get(at))
                .filter(|value| **value != Cell::Empty)
                .peekable();
            values.peek().is_some()
                && values.all(|value| {
                    value.number().is_some() || value.date(Some(DateOrder::DayFirst)).is_some()
                })
        })
        .collect();
    vec![
        kit::group(t("מה זוהה")).child(entity),
        kit::group(t("מה נמצא")).child(kit::stack(facts)),
        kit::group(t("השורות הראשונות כפי שייקראו"))
            .child(if rows.is_empty() {
                // "Another source" is already beside the page title.
                kit::empty_state(Icon::Document, t("בקובץ אין שורות נתונים"), None)
            } else {
                kit::table(headers, &vec![1.; shown], &figures, rows)
            })
            .children((hidden > 0).then(|| kit::note(t(&format!("ועוד {hidden} עמודות"))))),
    ]
}
