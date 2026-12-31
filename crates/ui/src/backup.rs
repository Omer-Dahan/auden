//! The backup page of the open business: back up now, the recent backup files, and where and
//! when they are written. The question asked while the window closes is drawn here too.

use std::path::{Path, PathBuf};

use auden_core::business::BusinessNumber;
use auden_store::{
    BackupKind, BackupSettings, BackupWarning, BusinessDb, OnClose, StoreError, StoredBackup,
    Written,
};
use chrono::NaiveDateTime;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, EventEmitter, FocusHandle, KeyDownEvent,
    PathPromptOptions, Window, div, prelude::*, px,
};

use crate::doc_new::{self, FormKey};
use crate::documents::day;
use crate::kit::{self, Progress, RowNav, Tone, Variant, Wording, ltr, t};
use crate::theme as th;

const WORDS: Wording = Wording {
    busy: "מגבים…",
    done: "הגיבוי נשמר ונבדק",
    failed: "הגיבוי נכשל",
};
const KEEP: [u32; 4] = [5, 10, 20, 50];
const KEYS: &str = "Ctrl+Enter גיבוי עכשיו, ↓ ↑ מעבר בין הגיבויים, Enter שחזור מהשורה";

pub(crate) fn run<T>(
    db: &Path,
    number: &str,
    work: impl FnOnce(&BusinessDb, &BusinessNumber) -> Result<T, StoreError>,
) -> Result<T, String> {
    let number: BusinessNumber = number.parse().map_err(|_| "מספר עסק לא תקין".to_owned())?;
    BusinessDb::open(db)
        .and_then(|db| work(&db, &number))
        .map_err(|error| error.to_string())
}

pub(crate) fn warning(db: &Path, number: &str) -> Option<BackupWarning> {
    let now = chrono::Local::now().naive_local();
    run(db, number, |db, number| db.backup_warning(number, now))
        .ok()
        .flatten()
}

/// The home screen's strip over a book that needs a backup.
pub(crate) fn strip(
    warning: &BackupWarning,
    now: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let (tone, title, body) = match warning {
        BackupWarning::Failed(reason) => (Tone::Bad, "הגיבוי האחרון נכשל", reason.clone()),
        BackupWarning::Old(Some(last)) => (
            Tone::Warn,
            "עבר יותר משבוע מאז הגיבוי האחרון",
            format!("הגיבוי האחרון: {}", ltr(day(*last))),
        ),
        BackupWarning::Old(None) => (
            Tone::Warn,
            "עוד לא נעשה גיבוי",
            "הספר קיים רק בעותק אחד".to_owned(),
        ),
    };
    let button = kit::button("home-backup", t("גיבוי עכשיו"), Variant::Primary).on_click(now);
    kit::banner(tone, t(title), Some(t(&body)))
        .child(div().flex_1())
        .child(button)
}

/// Where the close of the window stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Closing {
    Ask,
    Running,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Backup,
    /// Close without one.
    Close,
    Stay,
}

/// The question over the page while the window closes. `buttons` are the focus handles of
/// back up, close and stay, in this order; Tab walks the ones shown and Esc stays.
pub(crate) fn close_question(
    closing: &Closing,
    buttons: &[FocusHandle; 3],
    answer: impl Fn(Answer, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let (title, body) = match closing {
        Closing::Ask => (
            "לגבות לפני הסגירה?",
            "הספר השתנה מאז הגיבוי האחרון.".to_owned(),
        ),
        Closing::Running => (
            "מגבים לפני סגירה",
            "החלון ייסגר כשהגיבוי יסתיים.".to_owned(),
        ),
        Closing::Failed(reason) => ("הגיבוי נכשל. לסגור בכל זאת?", reason.clone()),
    };
    let [backup, close, stay] = buttons;
    let button = |id: &'static str, label: &str, variant, handle: &FocusHandle, what: Answer| {
        let answer = answer.clone();
        kit::button(id, t(label), variant)
            .track_focus(handle)
            .flex_1()
            .on_click(move |_, window, cx| answer(what, window, cx))
    };
    let close_variant = match closing {
        Closing::Failed(_) => Variant::Danger,
        _ => Variant::Quiet,
    };
    let without = button(
        "close-without",
        "סגירה בלי גיבוי",
        close_variant,
        close,
        Answer::Close,
    );
    let cancel = button("close-stay", "ביטול", Variant::Quiet, stay, Answer::Stay);
    let (first, rest, shown) = match closing {
        Closing::Ask => {
            let first = button(
                "close-backup",
                "גיבוי וסגירה",
                Variant::Primary,
                backup,
                Answer::Backup,
            );
            let rest = kit::row()
                .id("close-rest")
                .gap(px(th::S_8))
                .child(without)
                .child(cancel);
            (first, rest, buttons.to_vec())
        }
        _ => (
            without,
            kit::row().id("close-rest").child(cancel),
            vec![close.clone(), stay.clone()],
        ),
    };
    let step = move |back: bool, window: &mut Window, cx: &mut App| {
        let count = shown.len();
        let at = shown.iter().position(|f| f.is_focused(window));
        let to = match at {
            Some(at) if back => (at + count - 1) % count,
            Some(at) => (at + 1) % count,
            None => 0,
        };
        window.focus(&shown[to], cx);
    };
    let previous = step.clone();
    let esc = answer.clone();
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(kit::enter_veil("close-veil"))
        .child(kit::enter_dialog(
            "close-card",
            kit::dialog_frame(t(title), t(&body), first, rest.flex_1())
                .id("close-dialog")
                .key_context("Dialog")
                .on_action(move |_: &kit::DialogCancel, window, cx| esc(Answer::Stay, window, cx))
                .on_action(move |_: &kit::FocusNext, window, cx| step(false, window, cx))
                .on_action(move |_: &kit::FocusPrev, window, cx| previous(true, window, cx)),
            kit::CONFIRM_W,
        ))
}

struct Loaded {
    settings: BackupSettings,
    folder: PathBuf,
    files: Vec<StoredBackup>,
}

pub struct Backups {
    db: PathBuf,
    book: Option<String>,
    loaded: Option<Result<Loaded, String>>,
    progress: Option<Progress>,
    /// The second folder did not get the last backup.
    extra_error: Option<String>,
    /// The folder of the last export to other software, or why it failed.
    exported: Option<Result<PathBuf, String>>,
    nav: RowNav,
}

/// What the page asks of the shell, which holds the restore dialog.
pub(crate) enum Ask {
    Restore,
    RestoreFile(PathBuf),
}

impl EventEmitter<Ask> for Backups {}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.),
    }
}

fn when(taken: NaiveDateTime) -> String {
    format!("{} {}", day(taken.date()), taken.format("%H:%M"))
}

fn kind_name(kind: BackupKind) -> &'static str {
    match kind {
        BackupKind::Manual => "ידני",
        BackupKind::Automatic => "בסגירה",
        BackupKind::BeforeUpgrade => "לפני שדרוג",
    }
}

impl Backups {
    pub fn new(db: PathBuf, book: Option<String>) -> Self {
        Backups {
            db,
            book,
            loaded: None,
            progress: None,
            extra_error: None,
            exported: None,
            nav: RowNav::default(),
        }
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        // Read when the page is shown: checking every file of every book entered would be waste.
        self.loaded = None;
        self.progress = None;
        self.extra_error = None;
        self.exported = None;
        self.nav = RowNav::default();
        cx.notify();
    }

    pub fn visit(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        if !matches!(self.progress, Some(Progress::Busy)) {
            self.progress = None;
            self.extra_error = None;
            self.exported = None;
        }
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loaded = self.book.as_ref().map(|number| {
            run(&self.db, number, |db, number| {
                Ok(Loaded {
                    settings: db.backup_settings()?,
                    folder: db.backup_folder()?,
                    files: db.recent_backups(number)?,
                })
            })
        });
        cx.notify();
    }

    /// Back up the open business, off the UI thread.
    pub fn backup(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.book.clone() else {
            return;
        };
        if matches!(self.progress, Some(Progress::Busy)) {
            return;
        }
        self.progress = Some(Progress::Busy);
        self.extra_error = None;
        cx.notify();
        let (db, book) = (self.db.clone(), number.clone());
        let job = cx
            .background_executor()
            .spawn(async move { run(&db, &book, |db, number| db.backup_now(number)) });
        cx.spawn(async move |view, cx| {
            let outcome = job.await;
            // The view is gone only when the window closed.
            let _ = view.update(cx, |view, cx| {
                // Another business was entered meanwhile.
                if view.book.as_deref() != Some(number.as_str()) {
                    return;
                }
                view.finished(outcome, cx);
            });
        })
        .detach();
    }

    fn finished(&mut self, outcome: Result<Written, String>, cx: &mut Context<Self>) {
        self.progress = Some(match outcome {
            Ok(written) => {
                self.extra_error = written.extra_error;
                Progress::Done(written.file.display().to_string())
            }
            Err(error) => Progress::Failed(error),
        });
        self.reload(cx);
    }

    fn save(&mut self, change: impl FnOnce(&mut BackupSettings), cx: &mut Context<Self>) {
        let (Some(Ok(loaded)), Some(number)) = (&self.loaded, &self.book) else {
            return;
        };
        let mut settings = loaded.settings.clone();
        change(&mut settings);
        let saved = run(&self.db, number, |db, _| db.save_backup_settings(&settings));
        if let Err(error) = saved {
            self.progress = Some(Progress::Failed(error));
        }
        self.reload(cx);
    }

    fn choose(&mut self, extra: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("בחירת תיקיית גיבוי")),
        });
        cx.spawn(async move |view, cx| {
            let chosen = match chosen.await {
                Ok(Ok(Some(mut folders))) if !folders.is_empty() => Ok(folders.remove(0)),
                // The user closed the dialog.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => Err(format!("לא ניתן לפתוח את בחירת התיקייה: {error}")),
            };
            let _ = view.update(cx, |view, cx| match chosen {
                Ok(folder) if extra => view.save(|s| s.extra = Some(folder), cx),
                Ok(folder) => view.save(|s| s.folder = Some(folder), cx),
                Err(error) => {
                    view.progress = Some(Progress::Failed(error));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Ask for a folder and write the files that other software reads into it.
    pub fn export_foreign(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.book.clone() else {
            return;
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("בחירת תיקייה לייצוא")),
        });
        cx.spawn(async move |view, cx| {
            let chosen = match chosen.await {
                Ok(Ok(Some(mut folders))) if !folders.is_empty() => Ok(folders.remove(0)),
                // The user closed the dialog.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => Err(format!("לא ניתן לפתוח את בחירת התיקייה: {error}")),
            };
            let _ = view.update(cx, |view, cx| {
                // Another business was entered meanwhile.
                if view.book.as_deref() != Some(number.as_str()) {
                    return;
                }
                view.exported = Some(chosen.and_then(|folder| {
                    run(&view.db, &number, |db, number| {
                        db.open_book(number)?.export_foreign(&folder)
                    })?;
                    Ok(folder)
                }));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(doc_new::form_key(event, cx), Some(FormKey::Save)) {
            self.backup(cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// `AUDEN_DIALOG=list|damaged|failed` with `AUDEN_DEMO=1`: a few backups, one of them
    /// unreadable, or a backup into a folder that cannot be written.
    pub fn script(&mut self, step: &str, cx: &mut Context<Self>) {
        let demo = std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1");
        let Some(number) = self.book.clone().filter(|_| demo) else {
            return self.reload(cx);
        };
        let done = run(&self.db, &number, |db, number| match step {
            "list" | "damaged" => {
                let folder = db.backup_folder()?;
                let today = chrono::Local::now().date_naive();
                for (ago, time, suffix) in [(9, "174000", "_auto"), (2, "091500", "")] {
                    let written = db.backup_now(number)?.file;
                    let date = today - chrono::Days::new(ago);
                    let name = format!("{date}_{time}_{number}{suffix}.auden-backup");
                    std::fs::rename(written, folder.join(name))?;
                }
                db.backup_now(number)?;
                if step == "damaged" {
                    let date = today - chrono::Days::new(1);
                    let name = format!("{date}_180000_{number}_auto.auden-backup");
                    std::fs::write(folder.join(name), "damaged")?;
                }
                Ok(())
            }
            "failed" => {
                let blocked = db.backup_folder()?.with_extension("blocked");
                std::fs::write(&blocked, "")?;
                db.save_backup_settings(&BackupSettings {
                    folder: Some(blocked),
                    ..db.backup_settings()?
                })
            }
            _ => Ok(()),
        });
        self.reload(cx);
        match done {
            Err(error) => self.progress = Some(Progress::Failed(error)),
            Ok(()) if step == "failed" => self.backup(cx),
            Ok(()) => {}
        }
    }

    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.book.as_ref()?;
        let button = kit::button("backup-now", t("גיבוי עכשיו"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.backup(cx)));
        let restore = kit::button("backup-restore", t("שחזור מקובץ"), Variant::Quiet)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Restore)));
        let row = kit::row().gap(px(th::S_8)).child(button).child(restore);
        Some(row.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let loaded = match &self.loaded {
            Some(Ok(loaded)) => loaded,
            Some(Err(error)) => {
                let title = t("אי אפשר לקרוא את הגיבויים");
                return kit::banner(Tone::Bad, title, Some(t(error)));
            }
            None => return div(),
        };
        let progress = self
            .progress
            .as_ref()
            .map(|state| kit::progress(state, &WORDS));
        let extra_error = self.extra_error.as_ref().map(|error| {
            let title = t("העותק לתיקייה הנוספת לא נשמר");
            kit::banner(Tone::Warn, title, Some(t(error)))
        });
        let last = loaded.files.iter().find(|file| file.sound);
        let last = match last {
            Some(file) => format!("הגיבוי התקין האחרון: {}", ltr(when(file.taken))),
            None => "עוד אין גיבוי לעסק הזה".to_owned(),
        };

        let list = if loaded.files.is_empty() {
            kit::card().child(kit::empty(t(
                "אין עדיין גיבויים. Ctrl+Enter יוצר את הראשון",
            )))
        } else {
            let ids: Vec<i64> = (0..loaded.files.len() as i64).collect();
            let rows = self
                .nav
                .rows(&ids, cx)
                .into_iter()
                .zip(&loaded.files)
                .map(|(nav, file)| {
                    let state = match file.sound {
                        true => kit::status(t("תקין"), Tone::Ok),
                        false => kit::status(t("פגום"), Tone::Bad),
                    };
                    let cells = vec![
                        div().child(ltr(when(file.taken))).into_any_element(),
                        div().child(t(kind_name(file.kind))).into_any_element(),
                        div().child(ltr(size(file.bytes))).into_any_element(),
                        state.into_any_element(),
                    ];
                    (nav, cells)
                })
                .collect();
            let headers = ["תאריך ושעה", "סיבה", "גודל", "מצב"].map(t).to_vec();
            let view = cx.entity();
            kit::table_nav(
                headers,
                &[1.6, 1.2, 0.8, 0.8],
                &[0, 2],
                rows,
                move |id, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(Ok(loaded)) = &this.loaded
                            && let Some(file) = loaded.files.get(id as usize)
                        {
                            cx.emit(Ask::RestoreFile(file.path.clone()));
                        }
                    })
                },
            )
            .font_features(th::tabular())
        };
        let total: u64 = loaded.files.iter().map(|file| file.bytes).sum();
        let mut facts = format!(
            "הקבצים אינם מוצפנים. נפח הגיבויים ברשימה: {}.",
            ltr(size(total))
        );
        if loaded.settings.extra.is_none() {
            facts.push_str(" הגיבויים נשמרים באותו מחשב, ותקלה בדיסק תמחק גם אותם.");
        }

        let settings = self.settings(loaded, cx);
        let exported = self.exported.as_ref().map(|outcome| match outcome {
            Ok(folder) => {
                let folder = ltr(folder.display().to_string());
                kit::banner(Tone::Ok, t("הנתונים יוצאו"), Some(t(&folder)))
            }
            Err(error) => kit::banner(Tone::Bad, t("הייצוא נכשל"), Some(t(error))),
        });
        let export = kit::button("foreign-export", t("בחירת תיקייה וייצוא"), Variant::Quiet)
            .on_click(cx.listener(|this, _, _, cx| this.export_foreign(cx)));

        kit::groups()
            .children(exported)
            .children(progress)
            .children(extra_error)
            .child(
                kit::group(t("גיבויים אחרונים"))
                    .child(kit::small(t(&last)))
                    .child(list),
            )
            .child(settings)
            .child(
                kit::group(t("יצוא לתוכנה זרה"))
                    .child(kit::small(t("חשבונות, כרטיסים, פריטים ופקודות יומן")))
                    .child(kit::row().child(export)),
            )
            .child(kit::note(t(&facts)))
            .child(kit::note(t(KEYS)))
    }

    fn settings(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let settings = &loaded.settings;
        let view = cx.entity();
        let modes = [OnClose::Always, OnClose::Ask, OnClose::Never];
        let mode = modes.iter().position(|m| *m == settings.on_close);
        let on_close = kit::combo(
            "backup-on-close",
            kit::choices(["תמיד", "לשאול בסגירה", "כבוי"].map(t)),
            mode.unwrap_or_default(),
            move |i, _, cx| {
                view.update(cx, |this, cx| this.save(|s| s.on_close = modes[i], cx));
            },
        );
        let mut counts = KEEP.to_vec();
        if !counts.contains(&settings.keep) {
            counts.push(settings.keep);
        }
        let view = cx.entity();
        let selected = counts.iter().position(|c| *c == settings.keep);
        let keep = kit::combo(
            "backup-keep",
            kit::choices(counts.iter().map(|c| t(&c.to_string()))),
            selected.unwrap_or_default(),
            move |i, _, cx| {
                let count = counts[i];
                view.update(cx, |this, cx| this.save(|s| s.keep = count, cx));
            },
        );

        let button = |id: &'static str, label: &str| kit::button(id, t(label), Variant::Quiet);
        let folder = kit::row()
            .gap(px(th::S_8))
            .child(
                button("backup-folder", "שינוי")
                    .on_click(cx.listener(|this, _, _, cx| this.choose(false, cx))),
            )
            .children(settings.folder.is_some().then(|| {
                button("backup-folder-reset", "חזרה לברירת המחדל")
                    .on_click(cx.listener(|this, _, _, cx| this.save(|s| s.folder = None, cx)))
            }));
        let extra = kit::row()
            .gap(px(th::S_8))
            .child(
                button("backup-extra", "בחירה")
                    .on_click(cx.listener(|this, _, _, cx| this.choose(true, cx))),
            )
            .children(settings.extra.is_some().then(|| {
                button("backup-extra-remove", "הסרה")
                    .on_click(cx.listener(|this, _, _, cx| this.save(|s| s.extra = None, cx)))
            }));
        let path = |path: &Path| gpui::SharedString::from(ltr(path.display().to_string()));
        let extra_path = match &settings.extra {
            Some(folder) => path(folder),
            None => t("לא הוגדרה"),
        };
        kit::group(t("הגדרות, לכל העסקים")).child(kit::stack(vec![
            kit::setting(t("גיבוי בסגירה"))
                .sub(t("בסגירת החלון ובחזרה לרשימת העסקים, אם הספר השתנה"))
                .end(on_close),
            kit::setting(t("כמה גיבויים אוטומטיים לשמור"))
                .sub(t(
                    "האחרונים, ועוד אחד לכל יום בחודש האחרון ולכל חודש בשנה. ידניים לא נמחקים",
                ))
                .end(keep),
            kit::setting(t("תיקיית הגיבויים"))
                .sub(path(&loaded.folder))
                .end(folder),
            kit::setting(t("תיקייה נוספת")).sub(extra_path).end(extra),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_reads_in_the_unit_that_fits() {
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(340_000), "340 KB");
        assert_eq!(size(1_250_000), "1.2 MB");
    }
}
