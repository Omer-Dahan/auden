//! Saving a document for printing: ask for a folder, then write its HTML and PDF files there.

use std::path::PathBuf;

use auden_core::print::Mark;
use auden_store::{BusinessDb, PrintFiles, PrintSource, StoreError};
use gpui::{Context, Div, PathPromptOptions, Stateful, prelude::*};

use crate::kit::{self, Tone, Variant, ltr, t};

/// What the last save did, for the page to show.
pub(crate) type Outcome = Result<String, String>;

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

/// A button that saves the document and hands the outcome back to the view.
pub(crate) fn button<V: 'static>(
    id: (&'static str, u64),
    (label, variant): (&str, Variant),
    target: (PathBuf, String, PrintSource, Mark),
    done: fn(&mut V, Outcome),
    cx: &mut Context<V>,
) -> Stateful<Div> {
    kit::button(id, t(label), variant)
        .on_click(cx.listener(move |_, _, _, cx| save(target.clone(), done, cx)))
}

/// Asks for the folder, saves, and hands the outcome back to the view.
pub(crate) fn save<V: 'static>(
    (db, book, source, mark): (PathBuf, String, PrintSource, Mark),
    done: fn(&mut V, Outcome),
    cx: &mut Context<V>,
) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t("בחירת תיקייה לשמירה")),
    });
    cx.spawn(async move |view, cx| {
        let outcome = match chosen.await {
            Ok(Ok(Some(mut folders))) if !folders.is_empty() => {
                export(db, &book, source, mark, folders.remove(0))
                    .map(|files| ltr(files.pdf.display().to_string()).to_string())
                    .map_err(|error| error.to_string())
            }
            // The user closed the dialog.
            Ok(Ok(_)) | Err(_) => return,
            Ok(Err(error)) => Err(format!("לא ניתן לפתוח את בחירת התיקייה: {error}")),
        };
        // The view is gone only when the window closed.
        let _ = view.update(cx, |view, cx| {
            done(view, outcome);
            cx.notify();
        });
    })
    .detach();
}

pub(crate) fn banner(outcome: &Outcome) -> Div {
    match outcome {
        Ok(path) => kit::banner(Tone::Ok, t("קובצי ההדפסה נשמרו"), Some(t(path))),
        Err(error) => kit::banner(Tone::Bad, t("השמירה נכשלה"), Some(t(error))),
    }
}
