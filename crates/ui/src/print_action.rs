//! Saving a document for printing: ask for a folder, then write its HTML and PDF files there.

use std::path::PathBuf;

use auden_core::print::Mark;
use auden_store::{BusinessDb, PrintFiles, PrintSource, StoreError};
use gpui::{Context, Div, PathPromptOptions, Stateful, prelude::*};

use crate::kit::{self, Progress, Variant, Wording, t};

/// Where a page keeps what its last save for printing is doing.
pub(crate) type Slot<V> = fn(&mut V) -> &mut Option<Progress>;

const WORDS: Wording = Wording {
    busy: "מכינים את קובצי ההדפסה…",
    done: "קובצי ההדפסה נשמרו",
    failed: "השמירה נכשלה",
};

fn export(
    db: PathBuf,
    book: &str,
    source: PrintSource,
    mark: Mark,
    folder: PathBuf,
) -> Result<PrintFiles, StoreError> {
    BusinessDb::open(&db)?
        .open_book(&book.parse()?)?
        .export_print(source, mark, &folder)
}

/// A button that saves the document, showing its progress in `slot`.
pub(crate) fn button<V: 'static>(
    id: (&'static str, u64),
    (label, variant): (&str, Variant),
    target: (PathBuf, String, PrintSource, Mark),
    slot: Slot<V>,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    kit::button(id, t(label), variant)
        .on_click(cx.listener(move |_, _, _, cx| save(target.clone(), slot, cx)))
}

/// Asks for the folder, then saves the document off the UI thread.
pub(crate) fn save<V: 'static>(
    (db, book, source, mark): (PathBuf, String, PrintSource, Mark),
    slot: Slot<V>,
    cx: &mut Context<V>,
) {
    let job = move |folder| export(db, &book, source, mark, folder);
    save_with(job, slot, cx);
}

/// Asks for the folder, then runs `write` on it off the UI thread.
pub(crate) fn save_with<V: 'static>(
    write: impl FnOnce(PathBuf) -> Result<PrintFiles, StoreError> + Send + 'static,
    slot: Slot<V>,
    cx: &mut Context<V>,
) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t("בחירת תיקייה לשמירה")),
    });
    cx.spawn(async move |view, cx| {
        let chosen = match chosen.await {
            Ok(Ok(Some(mut folders))) if !folders.is_empty() => Ok(folders.remove(0)),
            // The user closed the dialog.
            Ok(Ok(_)) | Err(_) => return,
            Ok(Err(error)) => Err(format!("לא ניתן לפתוח את בחירת התיקייה: {error}")),
        };
        // The view is gone only when the window closed.
        let _ = view.update(cx, |view, cx| match chosen {
            Ok(folder) => {
                let job = move || {
                    write(folder)
                        .map(|files| files.pdf.display().to_string())
                        .map_err(|error| error.to_string())
                };
                kit::in_background(view, job, slot, cx);
            }
            Err(error) => {
                *slot(view) = Some(Progress::Failed(error));
                cx.notify();
            }
        });
    })
    .detach();
}

pub(crate) fn banner(state: &Progress) -> Div {
    kit::progress(state, &WORDS)
}
