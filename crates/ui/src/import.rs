//! יבוא נתונים: one screen over the steps of an import. Source and detection are built here:
//! pick a folder or a file, then see what the engine found in it before anything is written.
//! Refusals of the engine are shown as it words them.

use std::path::{Path, PathBuf};

use auden_core::import::{ImportBatch, Issue, Severity};
use auden_import::columns::{self, Detection};
use auden_import::table::{self, Cell, Format, Sheet};
use auden_import::uniform::{self, Summary};
use gpui::{AnyElement, Context, Div, PathPromptOptions, SharedString, div, prelude::*, px};

use crate::kit::{self, Icon, Tone, Variant, t};
use crate::theme as th;

/// The sample sources `AUDEN_DEMO=1` puts beside its registry.
pub const SAMPLE_FOLDER: &str = "uniform-sample";
pub const SAMPLE_TABLE: &str = "customers-sample.csv";

const PREVIEW_ROWS: usize = 5;
const PREVIEW_COLUMNS: usize = 6;
const LISTED_ISSUES: usize = 8;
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
        sheet: Sheet,
        detection: Detection,
    },
}

enum State {
    /// Waiting for a source, with the refusal of the last one.
    Source(Option<String>),
    Reading(PathBuf),
    Detection(PathBuf, Found),
}

fn read(path: &Path) -> Result<Found, String> {
    if path.is_dir() {
        let reading = uniform::read(path).map_err(|error| error.to_string())?;
        return Ok(Found::Export {
            summary: reading.summary,
            batch: Box::new(reading.batch),
            issues: reading.issues,
        });
    }
    let book = table::read(path).map_err(|error| error.to_string())?;
    let sheet = columns::sheet_of(&book)
        .map_err(|error| error.to_string())?
        .clone();
    Ok(Found::Table {
        format: book.format,
        detection: columns::detect(&sheet),
        sheet,
    })
}

pub struct Import {
    db: PathBuf,
    state: State,
    /// Counts the reads, so that a slow one cannot replace a newer choice.
    generation: u64,
}

impl Import {
    pub fn new(db: PathBuf) -> Self {
        Import {
            db,
            state: State::Source(None),
            generation: 0,
        }
    }

    /// The states `AUDEN_DIALOG` can ask for, over the demo's sample files.
    pub fn script(&mut self, dialog: &str, cx: &mut Context<Self>) {
        let name = match dialog {
            "folder" => SAMPLE_FOLDER,
            "table" => SAMPLE_TABLE,
            _ => return,
        };
        let folder = self.db.parent().unwrap_or(Path::new(""));
        self.open(folder.join(name), cx);
    }

    /// Reads `path` off the UI thread and shows what is in it.
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.state = State::Reading(path.clone());
        cx.notify();
        let source = path.clone();
        let reading = cx.background_executor().spawn(async move { read(&source) });
        cx.spawn(async move |view, cx| {
            let found = reading.await;
            // The view is gone only when the window closed.
            let _ = view.update(cx, |view, cx| {
                if view.generation == generation {
                    view.state = match found {
                        Ok(found) => State::Detection(path, found),
                        Err(refusal) => State::Source(Some(refusal)),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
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
                Err(refusal) => {
                    view.state = State::Source(Some(refusal));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.state, State::Detection(..)) {
            return None;
        }
        let back = kit::button("import-back", t("בחירת מקור אחר"), Variant::Standard).on_click(
            cx.listener(|this, _, _, cx| {
                this.state = State::Source(None);
                cx.notify();
            }),
        );
        Some(back.into_any_element())
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let step = usize::from(matches!(self.state, State::Detection(..)));
        let body = kit::groups().child(steps(step));
        match &self.state {
            State::Source(refusal) => body
                .children(refusal.as_ref().map(|refusal| {
                    kit::banner(Tone::Bad, t("אי אפשר לייבא מהמקור הזה"), Some(t(refusal)))
                }))
                .child(source_card(cx)),
            State::Reading(path) => body.child(
                kit::card().child(
                    kit::row()
                        .items_center()
                        .justify_center()
                        .gap(px(th::S_12))
                        .py(px(th::S_20))
                        .child(kit::busy_dot("import-busy", th::signal()))
                        .child(kit::para(t("קוראים את המקור…")))
                        .child(kit::small(file_name(path))),
                ),
            ),
            State::Detection(path, found) => match found {
                Found::Export {
                    summary,
                    batch,
                    issues,
                } => body.children(export_groups(path, summary, batch, issues)),
                Found::Table {
                    format,
                    sheet,
                    detection,
                } => body.children(table_groups(path, *format, sheet, detection)),
            },
        }
    }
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
    let rows = sheet
        .rows
        .iter()
        .take(PREVIEW_ROWS)
        .map(|row| {
            (0..shown)
                .map(|at| {
                    let text = row.cells.get(at).map(Cell::text).unwrap_or_default();
                    cell(data(&text))
                })
                .collect()
        })
        .collect();
    let hidden = width - shown;
    vec![
        kit::group(t("מה זוהה")).child(entity),
        kit::group(t("מה נמצא")).child(kit::stack(facts)),
        kit::group(t("השורות הראשונות כפי שייקראו"))
            .child(kit::table(headers, &vec![1.; shown], rows))
            .children((hidden > 0).then(|| kit::note(t(&format!("ועוד {hidden} עמודות"))))),
    ]
}
