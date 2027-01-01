//! The desktop app. `--book <number>` (or `AUDEN_BOOK`) opens a book, `--db <file>` (or
//! `AUDEN_DB`) picks the registry, `--data-dir <folder>` (or `AUDEN_DATA_DIR`) names the data
//! folder shared by the users of one machine, and `AUDEN_DEMO=1` replaces both with sample data.
//! `AUDEN_THEME=light|dark`, `AUDEN_DIR=rtl|ltr` pick the look and `AUDEN_PAGE` enters the
//! book's workspace on that page; without it the app opens on the launcher of all businesses.
//! `AUDEN_SIZE=<w>x<h>` sizes the window and `AUDEN_DIALOG=add|invalid` opens the add dialog of
//! the launcher or the customers page, and `detail` the first customer card or the newest tax invoice.
//! On the launcher `menu|edit|delete` opens the first card's menu, edit dialog or deletion question.
//! On journal `detail` opens the newest entry of a document, and `picker|picker-search` the
//! account picker. `new|new-filled|new-saved` there opens the entry form, fills it, and posts it.
//! `reverse` there opens the storno dialog of a final entry, and `bulk` marks the drafts.
//! On documents `new|new-filled|new-issued` opens the invoice form, fills it, and saves it.
//! On receipts `new|new-filled|new-saved` does the same with the receipt form.
//! On expenses `new|new-filled|new-saved` opens the invoice form, fills it, and saves it.
//! On ledger `empty|account|drafts|account-export` picks an account with no movements, the bank
//! account, one a draft touches, or writes the bank account's CSV file.
//! On deposits, with `AUDEN_DEMO=1`, `new|new-marked|new-saved|cheques|due|list|cancel` shows the
//! cheques that wait, two marked, a stored deposit, the cheques, the deposits and the cancellation
//! question; `setup` shows the accounts form.
//! On reports `trial-balance|pnl|vat|aging` picks the report and an `-export` suffix writes its
//! CSV file to `AUDEN_EXPORT_DIR`.
//! On card-match, with `AUDEN_DEMO=1`, `empty|difference|balanced|matched|report` shows that
//! state of a card.
//! On bank, with `AUDEN_DEMO=1`, `empty|statement|match|entry|undo|reconciled|report` enters the demo company
//! and shows an account with no
//! statement, with open rows, fully matched, or the reconciliation report.
//! There `ai-preview|ai-running|ai-proposals|ai-none|ai-failed|ai-saved` shows a state of the
//! search for matches, and on settings `ai-empty|ai-key-saved|ai-refused` the assistant's
//! settings; with `AUDEN_DEMO=1` every answer comes from a script and no key folder of the user
//! is touched.
//! On backup, with `AUDEN_DEMO=1`, `empty|list|damaged|failed` shows the page with no backups,
//! a few, an unreadable one or a failed run, and `closing|close-ask|close-failed` the question of
//! a closing window, and `summary|replace` the restore of the newest backup. On the launcher
//! `new-computer` shows an empty registry, and `restore|restore-folder|restored` the restore dialog
//! over it with three businesses to bring back. `AUDEN_DIALOG=copy` marks the window as a copy
//! opened for checking, as `--copy <date>` does.
//! On home `backup-old` shows the strip of an old backup.
//! On sales `month|customer|item` picks the view, with the same `-export` suffix.
//! On settings `changed|saved` types a new VAT rate (and saves it), `invalid` saves refused
//! values and `month` opens the fiscal month list; `home-changed|home-saved` edits the home screen
//! layout (and saves it) and `home-off` saves it with everything turned off.
//! On donations, with the demo, `sample[-export]` issues a few donations first.
//! On import, with `AUDEN_DEMO=1`, `bank-preview|bank-duplicates|bank-refusal` shows a bank
//! statement of the demo company before it is taken in.
//! On import `table|folder` reads the demo's sample file or export folder;
//! `mapping|validation|result` go on with the table of cards, `journal-validation|journal-result`
//! with the sample journal.
//! On journal, with `AUDEN_DEMO=1`, `closed|closed-detail` lock the current month.
//! `AUDEN_DEMO_EMPTY=1` with `AUDEN_DEMO=1` leaves the sample book empty.
//! `AUDEN_DIALOG=help` opens the shortcuts sheet, on any page.
//! `AUDEN_PAGE=kit` is the components gallery, for visual review only.

mod ai_settings;
mod backup;
mod bank;
mod bank_ai;
mod brand;
mod businesses;
mod card_match;
mod customers;
mod dashboard;
mod demo;
mod deposits;
mod doc_new;
mod documents;
mod donation_settings;
mod donor_summary;
mod expenses;
mod field;
mod gallery;
mod home;
mod home_settings;
mod import;
mod journal;
mod kit;
mod launcher;
mod ledger;
mod menubar;
mod print_action;
mod receipts;
mod reports;
mod restore;
mod sales_reports;
mod settings;
mod shell;
mod supplier_payments;
mod theme;

use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    auden_store::set_channel(auden_store::Channel::Ui);
    theme::load_env();
    let today = chrono::Local::now().date_naive();
    // Held until the window closes: dropping it removes the demo files.
    let mut demo_dir = None;
    let mut source = if std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1") {
        let dir = demo_dir.insert(tempfile::tempdir()?);
        demo::create(dir.path(), today)?
    } else {
        home::Source::parse(std::env::args().skip(1), |name| std::env::var(name).ok())?
    };
    if let Some(dir) = &source.data_dir {
        auden_store::set_data_dir(dir.clone());
    }
    let page = std::env::var("AUDEN_PAGE").unwrap_or_default();
    let dialog = std::env::var("AUDEN_DIALOG").unwrap_or_default();
    // The bank states have balances, which only the demo's company keeps.
    let bank_state =
        (page == "bank" && !dialog.is_empty()) || (page == "import" && dialog.starts_with("bank-"));
    if demo_dir.is_some() && bank_state {
        source.book = Some(demo::COMPANY.to_owned());
    }
    let (width, height) = std::env::var("AUDEN_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?))
        })
        .unwrap_or((1024, 700));
    gpui_platform::application().run(move |cx: &mut App| {
        kit::bind_keys(cx);
        if let Err(error) = cx.text_system().add_fonts(theme::fonts()) {
            eprintln!("the built-in font was not loaded: {error}");
        }
        // GPUI's X11 backend opens a window 2 px right of its origin; without this the window's
        // edge is cut off on a screen exactly as wide as the window.
        let x = if cfg!(target_os = "linux") { -2. } else { 0. };
        let bounds = Bounds::new(
            point(px(x), px(0.)),
            size(px(width.into()), px(height.into())),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("אודן".into()),
                // Windows: the app draws the title strip, with native caption-button hit areas.
                appears_transparent: cfg!(windows),
                ..Default::default()
            }),
            app_id: Some("auden".into()),
            icon: brand::window_icon(),
            window_min_size: Some(size(px(900.), px(600.))),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| shell::Shell::new(source, &page, &dialog, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
