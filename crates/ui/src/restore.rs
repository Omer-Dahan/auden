//! Restoring from the screen: one business from one file, every business of a folder of backups
//! (a new computer), or a copy that opens in a window of its own to be looked at.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use auden_core::business::{Business, BusinessNumber};
use auden_core::document::DocumentKind;
use auden_store::{BackupContents, BusinessDb, StoreError, StoredBackup};
use chrono::{NaiveDate, NaiveDateTime};
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, PathPromptOptions, Stateful, div,
    prelude::*, px,
};

use crate::documents::day;
use crate::field::Field;
use crate::kit::{self, Tone, Variant, ltr, t};
use crate::theme as th;

const SCANS: &str = "קבצים סרוקים לא נכללים בגיבוי";
/// How many of a business's backups are offered before asking for a file.
const OFFERED: usize = 4;

/// What the shell has to know about.
pub(crate) enum Event {
    /// The book of this business, or its line of the registry, was written.
    Changed(String),
    Closed,
}

/// What a book holds, in the numbers a restore is decided by.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Contents {
    entries: usize,
    last_entry: Option<NaiveDate>,
    /// Documents and receipts.
    documents: usize,
    last_invoice: Option<u32>,
    customers: usize,
}

impl Contents {
    fn is_empty(&self) -> bool {
        self.entries == 0 && self.documents == 0 && self.customers == 0
    }

    fn line(&self) -> String {
        let last = self
            .last_entry
            .map_or_else(String::new, |date| format!(", האחרונה {}", ltr(day(date))));
        format!(
            "פקודות: {}{last}. מסמכים וקבלות: {}. כרטיסים: {}",
            self.entries, self.documents, self.customers
        )
    }
}

/// A backup file that passed every check, against what is here now.
#[derive(Debug, Clone)]
struct Summary {
    file: PathBuf,
    business: Business,
    taken: Option<NaiveDateTime>,
    backup: Contents,
    /// `None` when there is no book to write over.
    current: Option<Contents>,
    listed: bool,
}

impl Summary {
    /// The business has a book with something in it.
    fn would_lose(&self) -> bool {
        self.current.as_ref().is_some_and(|c| !c.is_empty())
    }

    /// What replacing the book gives up.
    fn losses(&self) -> String {
        let current = self.current.clone().unwrap_or_default();
        let entries = current.entries.saturating_sub(self.backup.entries);
        let documents = current.documents.saturating_sub(self.backup.documents);
        let mut text = if entries + documents == 0 {
            "הספר הקיים יוחלף בתוכן הגיבוי, וכל שינוי שנעשה אחריו לא יהיה בספר.".to_owned()
        } else {
            let invoice = current
                .last_invoice
                .map_or_else(String::new, |n| format!(", עד חשבונית {n}"));
            format!(
                "אחרי הגיבוי נרשמו {entries} פקודות והופקו {documents} מסמכים{invoice}. \
                 הם לא יהיו בספר."
            )
        };
        if let Some(last) = current.last_invoice {
            text.push_str(&format!(" המספור ימשיך מ-{}.", last + 1));
        }
        text
    }
}

/// One business of a folder of backups: its newest sound file.
#[derive(Debug, Clone)]
struct Candidate {
    business: Business,
    file: PathBuf,
    /// It has a book here, which a folder restore never writes over.
    exists: bool,
    chosen: bool,
}

#[derive(Debug, Clone)]
struct Folder {
    path: PathBuf,
    found: Vec<Candidate>,
    /// Files and folders of the folder that cannot be restored from here, with the reason.
    refused: Vec<String>,
}

#[derive(Clone)]
enum Step {
    Pick,
    Busy(&'static str),
    Summary(Box<Summary>),
    Replace(Box<Summary>),
    Folder(Folder),
    Done {
        title: &'static str,
        lines: Vec<(Tone, String)>,
    },
}

/// What a background job found.
enum Outcome {
    Read(Result<Box<Summary>, String>),
    Listed(Result<Folder, String>),
    Finished {
        title: &'static str,
        lines: Vec<(Tone, String)>,
        changed: Vec<String>,
    },
}

type Spawn = Rc<dyn Fn(Command) -> std::io::Result<()>>;

pub(crate) struct Restore {
    db: PathBuf,
    /// `None` while closed.
    step: Option<Step>,
    /// The business of the page the restore was asked from: files of others are refused.
    fixed: Option<BusinessNumber>,
    businesses: Vec<Business>,
    /// The business picked in the list; past its end, the file says which.
    picked: usize,
    offered: Vec<StoredBackup>,
    /// The number typed to confirm a replacement.
    typed: Entity<Field>,
    /// Counts the steps, so that a job that finishes after one was left is ignored.
    run: u32,
    frame: FocusHandle,
    /// The button that has the focus when a step opens.
    first: FocusHandle,
    /// The control to focus once the step is drawn.
    landing: bool,
    spawn: Spawn,
    /// Stands in for the file chooser, which tests cannot drive.
    #[cfg(test)]
    pub(crate) answer: Option<PathBuf>,
}

impl EventEmitter<Event> for Restore {}

/// The local time a backup file's name starts with, as `create_backup` names them.
fn taken(file: &Path) -> Option<NaiveDateTime> {
    let name = file.file_name()?.to_str()?;
    NaiveDateTime::parse_from_str(name.get(..17)?, "%Y-%m-%d_%H%M%S").ok()
}

fn when(taken: Option<NaiveDateTime>) -> String {
    match taken {
        Some(at) => ltr(format!("{} {}", day(at.date()), at.format("%H:%M"))),
        None => "מועד לא ידוע".to_owned(),
    }
}

fn contents(registry: &BusinessDb, number: &BusinessNumber) -> Result<Contents, StoreError> {
    let book = registry.open_book(number)?;
    let (from, to) = (
        NaiveDate::from_ymd_opt(1900, 1, 1).unwrap_or_default(),
        NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or_default(),
    );
    let entries = book.list_entries(from, to)?;
    let mut found = Contents {
        entries: entries.len(),
        last_entry: entries.iter().map(|entry| entry.date).max(),
        documents: book.list_receipts(from, to)?.len(),
        last_invoice: None,
        customers: book.list_customers()?.len(),
    };
    for kind in DocumentKind::ALL {
        let documents = book.list_documents(kind, from, to)?;
        found.documents += documents.len();
        if kind == DocumentKind::TaxInvoice {
            found.last_invoice = documents.iter().filter_map(|d| d.number).max();
        }
    }
    Ok(found)
}

/// Reads `file` through a throwaway restore, which also tries the upgrade it would need.
fn inspect(db: &Path, file: &Path, expected: Option<&BusinessNumber>) -> Result<Summary, String> {
    let message = |error: StoreError| error.to_string();
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let copy = scratch.path().join("auden.db");
    let restored = auden_store::restore_business(file, &copy, expected, None).map_err(message)?;
    let number = restored.number;
    let copy = BusinessDb::open(&copy).map_err(message)?;
    let business = copy.find_business(&number).map_err(message)?;
    let backup = contents(&copy, &number).map_err(message)?;

    let registry = BusinessDb::open(db).map_err(message)?;
    let listed = match registry.find_business(&number) {
        Ok(_) => true,
        Err(StoreError::BusinessNotFound(_)) => false,
        Err(error) => return Err(error.to_string()),
    };
    let current = match listed && registry.book_path(&number).map_err(message)?.exists() {
        true => Some(contents(&registry, &number).map_err(message)?),
        false => None,
    };
    Ok(Summary {
        taken: taken(file),
        file: file.to_owned(),
        business,
        backup,
        current,
        listed,
    })
}

/// The newest sound backup of every business in `path`.
fn list_folder(db: &Path, path: &Path) -> Result<Folder, String> {
    let message = |error: StoreError| error.to_string();
    let registry = BusinessDb::open(db).map_err(message)?;
    let mut found: Vec<Candidate> = Vec::new();
    let mut refused = Vec::new();
    // Sorted by name, which starts with the time: a later file takes an earlier one's place.
    for listed in auden_store::list_backups(path).map_err(message)? {
        let name = listed.path.file_name().unwrap_or_default();
        let name = ltr(name.to_string_lossy());
        match listed.contents {
            Ok(BackupContents::Business(business)) => {
                let exists = registry
                    .book_path(&business.number)
                    .is_ok_and(|book| book.exists());
                found.retain(|c| c.business.number != business.number);
                found.push(Candidate {
                    business: *business,
                    file: listed.path,
                    exists,
                    chosen: !exists,
                });
            }
            Ok(BackupContents::Folder(_)) => refused.push(format!(
                "{name}: תיקיית גיבוי בתבנית ישנה, משוחזרת בשורת הפקודה"
            )),
            Err(error) => refused.push(format!("{name}: {error}")),
        }
    }
    if found.is_empty() && refused.is_empty() {
        return Err("אין בתיקייה קובצי גיבוי".to_owned());
    }
    found.sort_by(|a, b| a.business.name.cmp(&b.business.name));
    Ok(Folder {
        path: path.to_owned(),
        found,
        refused,
    })
}

fn restore_one(db: &Path, summary: &Summary) -> Outcome {
    let number = &summary.business.number;
    let done = match summary.current {
        // The book exists and the user chose to write over it, or it is empty.
        Some(_) => auden_store::replace_book(&summary.file, db, number).map(|replaced| {
            let safety = ltr(replaced.safety.display().to_string());
            format!("גיבוי של הספר כפי שהיה לפני השחזור: {safety}")
        }),
        None => auden_store::restore_business(&summary.file, db, Some(number), None)
            .map(|restored| format!("הספר נכתב אל {}", ltr(restored.book.display().to_string()))),
    };
    let name = &summary.business.name;
    match done {
        Ok(detail) => Outcome::Finished {
            title: "השחזור הסתיים",
            lines: vec![
                (Tone::Ok, format!("{name} שוחזר")),
                (Tone::Neutral, detail),
                (Tone::Neutral, SCANS.to_owned()),
            ],
            changed: vec![number.as_str().to_owned()],
        },
        Err(error) => Outcome::Finished {
            title: "השחזור נכשל",
            lines: vec![(Tone::Bad, error.to_string())],
            changed: Vec::new(),
        },
    }
}

fn restore_all(db: &Path, chosen: &[Candidate]) -> Outcome {
    let mut lines = Vec::new();
    let mut changed = Vec::new();
    for candidate in chosen {
        let number = &candidate.business.number;
        let name = &candidate.business.name;
        match auden_store::restore_business(&candidate.file, db, Some(number), None) {
            Ok(_) => {
                lines.push((Tone::Ok, format!("{name} שוחזר")));
                changed.push(number.as_str().to_owned());
            }
            Err(error) => lines.push((Tone::Bad, format!("{name}: {error}"))),
        }
    }
    let summary = format!("שוחזרו {} מתוך {}", changed.len(), chosen.len());
    lines.insert(0, (Tone::Neutral, summary));
    lines.push((Tone::Neutral, SCANS.to_owned()));
    Outcome::Finished {
        title: "השחזור הסתיים",
        lines,
        changed,
    }
}

/// Restores into a folder of its own and builds the command that opens it in another window.
/// The copy stays in the temporary folder, for the window that reads it.
fn copy_command(summary: &Summary) -> Result<Command, String> {
    let folder = tempfile::Builder::new()
        .prefix("auden-copy-")
        .tempdir()
        .map_err(|error| error.to_string())?
        .keep();
    let db = folder.join("auden.db");
    let number = &summary.business.number;
    auden_store::restore_business(&summary.file, &db, Some(number), None)
        .map_err(|error| error.to_string())?;
    let mut command = Command::new(std::env::current_exe().map_err(|error| error.to_string())?);
    let date = summary.taken.map(|at| day(at.date()));
    command
        .arg("--db")
        .arg(db)
        .arg("--book")
        .arg(number.as_str())
        .arg("--copy")
        .arg(date.unwrap_or_default());
    // The other window shows this copy and nothing the environment points at.
    for name in [
        "AUDEN_DEMO",
        "AUDEN_DIALOG",
        "AUDEN_PAGE",
        "AUDEN_DB",
        "AUDEN_BOOK",
        "AUDEN_DATA_DIR",
    ] {
        command.env_remove(name);
    }
    Ok(command)
}

fn spawn_detached(mut command: Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    // Collects its exit status; the window lives on its own.
    std::thread::spawn(move || child.wait());
    Ok(())
}

impl Restore {
    pub fn new(db: PathBuf, cx: &mut Context<Self>) -> Self {
        let typed = cx.new(|cx| Field::new(true, cx));
        cx.observe(&typed, |_, _, cx| cx.notify()).detach();
        Restore {
            db,
            step: None,
            fixed: None,
            businesses: Vec::new(),
            picked: 0,
            offered: Vec::new(),
            typed,
            run: 0,
            frame: cx.focus_handle(),
            first: cx.focus_handle().tab_index(0).tab_stop(true),
            landing: false,
            spawn: Rc::new(spawn_detached),
            #[cfg(test)]
            answer: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.step.is_some()
    }

    fn read_businesses(&mut self) {
        let listed = BusinessDb::open(&self.db).and_then(|db| db.list_businesses());
        // A registry that cannot be read is reported by the restore itself.
        self.businesses = listed.unwrap_or_default();
    }

    /// The question of what to restore from. `fixed` is the business of the asking page.
    pub fn open(&mut self, fixed: Option<&str>, cx: &mut Context<Self>) {
        kit::close_menu();
        self.fixed = fixed.and_then(|number| number.parse().ok());
        self.read_businesses();
        self.picked = 0;
        self.offer();
        self.show(Step::Pick, cx);
    }

    /// Straight to the summary of one file of the business `fixed`.
    pub fn open_file(&mut self, fixed: &str, file: PathBuf, cx: &mut Context<Self>) {
        kit::close_menu();
        self.fixed = fixed.parse().ok();
        self.read_businesses();
        self.read(file, cx);
    }

    fn show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.run += 1;
        self.step = Some(step);
        self.landing = true;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if matches!(self.step, Some(Step::Busy(_))) {
            return;
        }
        kit::close_menu();
        self.run += 1;
        self.step = None;
        cx.emit(Event::Closed);
        cx.notify();
    }

    /// Esc and the second button: one step back, or out.
    fn back(&mut self, cx: &mut Context<Self>) {
        match self.step.take() {
            Some(Step::Replace(summary)) => self.show(Step::Summary(summary), cx),
            step => {
                self.step = step;
                self.close(cx);
            }
        }
    }

    pub fn take_land(&mut self) -> Option<FocusHandle> {
        if !std::mem::take(&mut self.landing) || self.step.is_none() {
            return None;
        }
        // While a job runs there is nothing to press.
        Some(match self.step {
            Some(Step::Busy(_)) => self.frame.clone(),
            _ => self.first.clone(),
        })
    }

    /// The business whose files are offered and expected.
    fn expected(&self) -> Option<BusinessNumber> {
        self.fixed
            .clone()
            .or_else(|| self.businesses.get(self.picked).map(|b| b.number.clone()))
    }

    fn offer(&mut self) {
        // The backup page lists the files of its own business already.
        let number = self
            .businesses
            .get(self.picked)
            .filter(|_| self.fixed.is_none());
        let found = number.and_then(|business| {
            let db = BusinessDb::open(&self.db).ok()?;
            db.recent_backups(&business.number).ok()
        });
        let sound = found.unwrap_or_default().into_iter().filter(|f| f.sound);
        self.offered = sound.take(OFFERED).collect();
    }

    fn start(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Outcome + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.show(Step::Busy(label), cx);
        let run = self.run;
        let job = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            // The view is gone only when the window closed.
            let _ = view.update(cx, |view, cx| {
                if view.run == run {
                    view.finished(outcome, cx);
                }
            });
        })
        .detach();
    }

    fn finished(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        let failed = |title, error| Step::Done {
            title,
            lines: vec![(Tone::Bad, error)],
        };
        let step = match outcome {
            Outcome::Read(Ok(summary)) => Step::Summary(summary),
            Outcome::Read(Err(error)) => failed("אי אפשר לשחזר מהקובץ", error),
            Outcome::Listed(Ok(folder)) => Step::Folder(folder),
            Outcome::Listed(Err(error)) => failed("אי אפשר לשחזר מהתיקייה", error),
            Outcome::Finished {
                title,
                lines,
                changed,
            } => {
                for number in changed {
                    cx.emit(Event::Changed(number));
                }
                Step::Done { title, lines }
            }
        };
        self.show(step, cx);
    }

    fn read(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        let (db, expected) = (self.db.clone(), self.expected());
        let work = move || Outcome::Read(inspect(&db, &file, expected.as_ref()).map(Box::new));
        self.start("בודקים את הקובץ…", work, cx);
    }

    fn chosen(&mut self, folder: bool, path: PathBuf, cx: &mut Context<Self>) {
        if folder {
            let db = self.db.clone();
            let work = move || Outcome::Listed(list_folder(&db, &path));
            self.start("בודקים את התיקייה…", work, cx);
        } else {
            self.read(path, cx);
        }
    }

    fn choose(&mut self, folder: bool, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(path) = self.answer.clone() {
            return self.chosen(folder, path, cx);
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(t(if folder {
                "בחירת תיקיית גיבויים"
            } else {
                "בחירת קובץ גיבוי"
            })),
        });
        let run = self.run;
        cx.spawn(async move |view, cx| {
            let chosen = match chosen.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => Ok(paths.remove(0)),
                // The user closed the chooser.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => Err(format!("לא ניתן לפתוח את בחירת הקבצים: {error}")),
            };
            let _ = view.update(cx, |view, cx| {
                if view.run != run {
                    return;
                }
                match chosen {
                    Ok(path) => view.chosen(folder, path, cx),
                    Err(error) => view.finished(Outcome::Read(Err(error)), cx),
                }
            });
        })
        .detach();
    }

    fn restore(&mut self, summary: Summary, cx: &mut Context<Self>) {
        let db = self.db.clone();
        self.start("משחזרים…", move || restore_one(&db, &summary), cx);
    }

    fn open_copy(&mut self, summary: &Summary, cx: &mut Context<Self>) {
        let opened = copy_command(summary)
            .and_then(|command| (self.spawn)(command).map_err(|error| error.to_string()));
        let (title, line) = match opened {
            Ok(()) => (
                "העותק נפתח בחלון נוסף",
                (Tone::Ok, "הספר הפעיל לא השתנה".to_owned()),
            ),
            Err(error) => ("העותק לא נפתח", (Tone::Bad, error)),
        };
        let step = Step::Done {
            title,
            lines: vec![line],
        };
        self.show(step, cx);
    }

    fn restore_folder(&mut self, cx: &mut Context<Self>) {
        let Some(Step::Folder(folder)) = &self.step else {
            return;
        };
        let chosen: Vec<Candidate> = folder.found.iter().filter(|c| c.chosen).cloned().collect();
        if chosen.is_empty() {
            return;
        }
        let db = self.db.clone();
        self.start("משחזרים…", move || restore_all(&db, &chosen), cx);
    }

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        variant: Variant,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        kit::button(id, t(label), variant)
            .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
    }

    /// The restore dialog, when open. It covers the whole window.
    pub fn dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let step = self.step.clone()?;
        let (title, buttons, rows) = match step {
            Step::Pick => self.pick_rows(cx),
            Step::Busy(label) => (
                "שחזור מגיבוי".to_owned(),
                [
                    kit::disabled_button("restore-cancel", t("ביטול")),
                    kit::disabled_button("restore-go", t("שחזור")),
                ],
                vec![kit::busy(label, None)],
            ),
            Step::Summary(summary) => self.summary_rows(*summary, cx),
            Step::Replace(summary) => self.replace_rows(*summary, cx),
            Step::Folder(folder) => self.folder_rows(folder, cx),
            Step::Done { title, lines } => {
                let again = self.button(
                    "restore-again",
                    "שחזור נוסף",
                    Variant::Quiet,
                    cx,
                    |this, cx| {
                        let fixed = this.fixed.as_ref().map(|n| n.as_str().to_owned());
                        this.open(fixed.as_deref(), cx);
                    },
                );
                let close = self
                    .button("restore-close", "סגירה", Variant::Primary, cx, Self::close)
                    .track_focus(&self.first);
                let rows = lines
                    .into_iter()
                    .map(|(tone, line)| {
                        let line = match tone {
                            Tone::Neutral => kit::fill(kit::para(t(&line))),
                            _ => kit::status(t(&line), tone),
                        };
                        div().flex().items_center().px(px(th::S_16)).child(line)
                    })
                    .collect();
                (title.to_owned(), [again, close], rows)
            }
        };
        let view = cx.entity();
        Some(kit::form_dialog(
            "restore",
            &self.frame,
            t(&title),
            buttons,
            None,
            rows,
            move |cx: &mut App| view.update(cx, |this, cx| this.back(cx)),
        ))
    }

    fn pick_rows(&mut self, cx: &mut Context<Self>) -> (String, [Stateful<Div>; 2], Vec<Div>) {
        // With nothing registered this is a new computer, and a folder is the way in.
        let new_computer = self.fixed.is_none() && self.businesses.is_empty();
        let mut rows = Vec::new();
        if self.fixed.is_none() && !new_computer {
            let mut names: Vec<_> = self.businesses.iter().map(|b| t(&b.name)).collect();
            names.push(t("עסק אחר, לפי הקובץ"));
            let view = cx.entity();
            let combo = kit::combo(
                "restore-business",
                kit::choices(names),
                self.picked,
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        this.picked = i;
                        this.offer();
                        cx.notify();
                    })
                },
            );
            rows.push(kit::setting(t("עסק")).end(combo));
        }
        for (i, file) in self.offered.iter().enumerate() {
            let path = file.path.clone();
            let pick = self.button(
                ("restore-offered", i),
                "בחירה",
                Variant::Quiet,
                cx,
                move |this, cx| this.read(path.clone(), cx),
            );
            rows.push(kit::setting(t(&when(Some(file.taken)))).end(pick));
        }
        let cancel = self.button("restore-cancel", "ביטול", Variant::Standard, cx, Self::back);
        let folder = |this: &mut Self, cx: &mut Context<Self>| this.choose(true, cx);
        let file = |this: &mut Self, cx: &mut Context<Self>| this.choose(false, cx);
        let primary = if new_computer {
            let button = self.button("restore-file", "בחירת קובץ", Variant::Quiet, cx, file);
            rows.push(
                kit::setting(t("עסק אחד"))
                    .sub(t("מקובץ גיבוי אחד"))
                    .end(button),
            );
            self.button(
                "restore-folder",
                "בחירת תיקייה",
                Variant::Primary,
                cx,
                folder,
            )
        } else {
            if self.fixed.is_none() {
                let button =
                    self.button("restore-folder", "בחירת תיקייה", Variant::Quiet, cx, folder);
                rows.push(
                    kit::setting(t("כל העסקים"))
                        .sub(t("מתיקיית גיבויים"))
                        .end(button),
                );
            } else {
                rows.push(kit::setting(t("בוחרים קובץ גיבוי של העסק הפתוח")).end(div()));
            }
            self.button("restore-file", "בחירת קובץ", Variant::Primary, cx, file)
        };
        (
            "שחזור מגיבוי".to_owned(),
            [cancel, primary.track_focus(&self.first)],
            rows,
        )
    }

    fn summary_rows(
        &mut self,
        summary: Summary,
        cx: &mut Context<Self>,
    ) -> (String, [Stateful<Div>; 2], Vec<Div>) {
        let number = ltr(summary.business.number.as_str());
        let fact = |label: &str, value: String| kit::setting(t(label)).sub(t(&value)).end(div());
        let mut rows = vec![
            fact("עסק", format!("{} · {number}", summary.business.name)),
            fact("מועד הגיבוי", when(summary.taken)),
            fact("בגיבוי", summary.backup.line()),
        ];
        rows.push(match &summary.current {
            Some(current) => fact("בספר הקיים", current.line()),
            None => fact("בספר הקיים", "לעסק אין ספר במחשב הזה".to_owned()),
        });
        rows.push(fact("קובץ", ltr(summary.file.display().to_string())));
        let cancel = self.button("restore-cancel", "ביטול", Variant::Standard, cx, Self::back);
        let primary = if summary.would_lose() {
            let replaced = summary.clone();
            let replace = self.button(
                "restore-replace",
                "החלפת הספר הקיים",
                Variant::Danger,
                cx,
                move |this, cx| {
                    this.typed.update(cx, |f, cx| f.set("", cx));
                    this.show(Step::Replace(Box::new(replaced.clone())), cx);
                },
            );
            rows.push(
                kit::setting(t("שחזור לתוך הספר"))
                    .sub(t("לפני ההחלפה נשמר גיבוי של המצב הנוכחי"))
                    .end(replace),
            );
            self.button(
                "restore-copy",
                "פתיחת עותק לבדיקה",
                Variant::Primary,
                cx,
                move |this, cx| this.open_copy(&summary, cx),
            )
        } else {
            let label = match summary.listed {
                true => "שחזור",
                false => "הוספת העסק ושחזור",
            };
            self.button(
                "restore-go",
                label,
                Variant::Primary,
                cx,
                move |this, cx| this.restore(summary.clone(), cx),
            )
        };
        (
            "שחזור מגיבוי".to_owned(),
            [cancel, primary.track_focus(&self.first)],
            rows,
        )
    }

    fn replace_rows(
        &mut self,
        summary: Summary,
        cx: &mut Context<Self>,
    ) -> (String, [Stateful<Div>; 2], Vec<Div>) {
        let number = summary.business.number.as_str().to_owned();
        let confirmed = self.typed.read(cx).text().trim() == number;
        let rows = vec![
            div()
                .flex()
                .items_center()
                .px(px(th::S_16))
                .py(px(th::S_12))
                .child(kit::fill(
                    kit::para(t(&summary.losses())).text_color(th::ink()),
                )),
            kit::setting(t("להחלפה מקלידים את מספר העסק"))
                .sub(t(&ltr(&number)))
                .end(div().w(px(200.)).child(self.typed.clone())),
        ];
        let cancel = self
            .button("restore-cancel", "ביטול", Variant::Standard, cx, Self::back)
            .track_focus(&self.first);
        let replace = if confirmed {
            self.button(
                "restore-go",
                "החלפת הספר",
                Variant::Danger,
                cx,
                move |this, cx| this.restore(summary.clone(), cx),
            )
        } else {
            kit::disabled_button("restore-go", t("החלפת הספר"))
        };
        ("להחליף את הספר?".to_owned(), [cancel, replace], rows)
    }

    fn folder_rows(
        &mut self,
        folder: Folder,
        cx: &mut Context<Self>,
    ) -> (String, [Stateful<Div>; 2], Vec<Div>) {
        let mut rows: Vec<Div> = folder
            .found
            .iter()
            .enumerate()
            .map(|(i, candidate)| {
                let number = ltr(candidate.business.number.as_str());
                let about = format!("{number} · גיבוי מ-{}", when(taken(&candidate.file)));
                let row = kit::setting(t(&candidate.business.name)).sub(t(&about));
                if candidate.exists {
                    return row.end(kit::status(t("כבר קיים כאן"), Tone::Neutral));
                }
                let toggle = kit::toggle(("restore-choose", i), candidate.chosen).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(Step::Folder(folder)) = &mut this.step
                            && let Some(candidate) = folder.found.get_mut(i)
                        {
                            candidate.chosen = !candidate.chosen;
                            cx.notify();
                        }
                    }),
                );
                row.end(toggle)
            })
            .collect();
        rows.extend(folder.refused.iter().map(|reason| {
            div()
                .flex()
                .items_center()
                .px(px(th::S_16))
                .child(kit::status(t(reason), Tone::Bad))
        }));
        let path = ltr(folder.path.display().to_string());
        rows.push(kit::setting(t("תיקייה")).sub(t(&path)).end(div()));
        rows.push(kit::setting(t(SCANS)).end(div()));

        let count = folder.found.iter().filter(|c| c.chosen).count();
        let cancel = self.button("restore-cancel", "ביטול", Variant::Standard, cx, Self::back);
        let label = match count {
            1 => "שחזור עסק אחד".to_owned(),
            _ => format!("שחזור {count} עסקים"),
        };
        let go = if count > 0 {
            self.button(
                "restore-go",
                &label,
                Variant::Primary,
                cx,
                Self::restore_folder,
            )
        } else {
            kit::disabled_button("restore-go", t(&label))
        };
        (
            "שחזור מתיקייה".to_owned(),
            [cancel, go.track_focus(&self.first)],
            rows,
        )
    }

    /// `AUDEN_DIALOG=restore|restore-folder|restored|summary|replace` with `AUDEN_DEMO=1`.
    pub fn script(&mut self, step: &str, folder: &Path, book: &str, cx: &mut Context<Self>) {
        match step {
            "restore" => self.open(None, cx),
            "restore-folder" | "restored" => {
                self.open(None, cx);
                if let Ok(found) = list_folder(&self.db, folder) {
                    self.show(Step::Folder(found), cx);
                }
                if step == "restored" {
                    self.restore_folder(cx);
                }
            }
            "summary" | "replace" => {
                let file = std::fs::read_dir(folder).ok().and_then(|found| {
                    let files = found.flatten().map(|entry| entry.path());
                    files
                        .filter(|file| file.to_string_lossy().contains(book))
                        .max()
                });
                let summary = file.and_then(|file| inspect(&self.db, &file, None).ok());
                let Some(summary) = summary else {
                    return;
                };
                self.read_businesses();
                self.show(
                    match step {
                        "summary" => Step::Summary(Box::new(summary)),
                        _ => Step::Replace(Box::new(summary)),
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn set_spawn(&mut self, spawn: Spawn) {
        self.spawn = spawn;
    }

    /// The step by name, for tests.
    #[cfg(test)]
    pub(crate) fn step_name(&self) -> &'static str {
        match self.step {
            None => "closed",
            Some(Step::Pick) => "pick",
            Some(Step::Busy(_)) => "busy",
            Some(Step::Summary(_)) => "summary",
            Some(Step::Replace(_)) => "replace",
            Some(Step::Folder(_)) => "folder",
            Some(Step::Done { .. }) => "done",
        }
    }
}

/// Three businesses backed up into `dir/backups-to-restore`, from a demo registry at `db`.
pub(crate) fn sample_folder(db: &Path, dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let registry = BusinessDb::open(db)?;
    let third = Business {
        name: "מאפיית הגליל".to_owned(),
        number: "514280957".parse()?,
        kind: auden_core::business::BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: auden_core::business::VatStatus::Liable,
    };
    registry.add_business(&third)?;
    let folder = dir.join("backups-to-restore");
    for business in registry.list_businesses()? {
        registry.open_book(&business.number)?;
        auden_store::create_backup(db, &business.number, &folder)?;
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_file_name_says_when_it_was_taken() {
        let at = taken(Path::new(
            "/x/2026-12-30_174000_513456780_auto.auden-backup",
        ));
        assert_eq!(when(at), ltr("30/12/2026 17:40"));
        assert_eq!(taken(Path::new("renamed.auden-backup")), None);
    }

    #[test]
    fn a_replacement_says_what_is_lost_and_where_numbering_goes_on() {
        let summary = Summary {
            file: PathBuf::new(),
            business: Business {
                name: "א".to_owned(),
                number: "513456780".parse().unwrap(),
                kind: auden_core::business::BusinessType::Licensed,
                address: String::new(),
                phone: String::new(),
                email: String::new(),
                start_year: None,
                active: true,
                vat_status: auden_core::business::VatStatus::Liable,
            },
            taken: None,
            backup: Contents {
                entries: 2,
                documents: 1,
                ..Contents::default()
            },
            current: Some(Contents {
                entries: 16,
                documents: 4,
                last_invoice: Some(1042),
                ..Contents::default()
            }),
            listed: true,
        };
        let text = summary.losses();
        for part in ["14 פקודות", "3 מסמכים", "חשבונית 1042", "מ-1043"] {
            assert!(text.contains(part), "{text}");
        }
    }
}
