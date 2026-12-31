//! A bank statement on the import screen, entered from the bank page: choose a file, see what
//! each of its lines would do to the chosen account, and take it in. Nothing is stored before
//! the confirmation.

use std::path::{Path, PathBuf};

use auden_core::bank::{StatementEntry, StatementLine};
use auden_import::statement;
use auden_store::{BankAccount, BankAccountCard, BookDb, ImportReport};
use gpui::{
    AnyElement, Context, Div, KeyDownEvent, PathPromptOptions, Stateful, Window, div, prelude::*,
    px,
};

use super::{Event, Import, LISTED_ROWS, cell, data, file_name, grouped, open_book};
use crate::bank::account_label;
use crate::doc_new::{self, FormKey};
use crate::journal;
use crate::kit::{self, Icon, Tone, Variant, t};
use crate::theme as th;

pub(super) struct Statement {
    /// The accounts a statement can be taken into.
    accounts: Vec<BankAccountCard>,
    selected: usize,
    /// The file that was read.
    file: Option<(PathBuf, Vec<StatementLine>)>,
    phase: Phase,
    /// The last thing the file or the book refused.
    refusal: Option<String>,
}

enum Phase {
    Choosing,
    Preview(ImportReport),
    Done(ImportReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineStatus {
    New,
    Existing,
}

/// The readable lines of the file in file order, each with what the report did with it. Of
/// equal lines the account takes the earlier ones as already held, so the added are the last.
fn statuses<'a>(
    lines: &'a [StatementLine],
    added: &[StatementEntry],
) -> Vec<(usize, &'a StatementEntry, LineStatus)> {
    let mut left = added.len();
    let mut found: Vec<_> = lines
        .iter()
        .rev()
        .filter_map(|line| {
            let entry = line.entry.as_ref().ok()?;
            let new = left > 0 && added[left - 1] == *entry;
            left -= usize::from(new);
            let status = if new {
                LineStatus::New
            } else {
                LineStatus::Existing
            };
            Some((line.line, entry, status))
        })
        .collect();
    found.reverse();
    found
}

impl Import {
    fn statement_book(&self) -> Result<BookDb, String> {
        let book = self.book.as_ref().ok_or_else(String::new)?;
        open_book(&self.db, book)
    }

    /// Turns the screen to a statement for `account`.
    pub fn start_statement(&mut self, account: BankAccount, cx: &mut Context<Self>) {
        let listed = self
            .statement_book()
            .and_then(|book| book.list_bank_accounts().map_err(|error| error.to_string()));
        let refusal = listed.as_ref().err().cloned();
        let mut accounts = listed.unwrap_or_default();
        accounts.retain(|card| card.active);
        let selected = accounts.iter().position(|card| card.account == account);
        self.statement = Some(Statement {
            selected: selected.unwrap_or(0),
            accounts,
            file: None,
            phase: Phase::Choosing,
            refusal,
        });
        self.landing = true;
        cx.notify();
    }

    fn statement_account(&self) -> Option<BankAccount> {
        let statement = self.statement.as_ref()?;
        Some(statement.accounts.get(statement.selected)?.account)
    }

    fn leave_statement(&mut self, cx: &mut Context<Self>) {
        self.statement = None;
        cx.emit(Event::Bank);
        cx.notify();
    }

    pub fn choose_statement(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("בחירת קובץ דף בנק")),
        });
        let asked = (self.book.clone(), self.statement_account());
        cx.spawn(async move |view, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => Ok(paths.remove(0)),
                // The user closed the dialog.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => Err(format!("לא ניתן לפתוח את חלון הבחירה: {error}")),
            };
            let _ = view.update(cx, |view, cx| {
                // Another business or account may have been chosen while the dialog was open.
                if asked == (view.book.clone(), view.statement_account()) {
                    view.read_statement(path, cx);
                }
            });
        })
        .detach();
    }

    fn read_statement(&mut self, path: Result<PathBuf, String>, cx: &mut Context<Self>) {
        let read = path.and_then(|path| {
            let lines = statement::read(&path).map_err(|error| error.to_string())?;
            Ok((path, lines))
        });
        let Some(statement) = &mut self.statement else {
            return;
        };
        match read {
            Ok(file) => statement.file = Some(file),
            Err(refusal) => {
                statement.file = None;
                statement.phase = Phase::Choosing;
                statement.refusal = Some(refusal);
                self.landing = true;
                cx.notify();
                return;
            }
        }
        self.preview_statement(cx);
    }

    /// What the file would do to the chosen account.
    fn preview_statement(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Some(statement)) = (self.statement_account(), &self.statement) else {
            return;
        };
        let Some((_, lines)) = &statement.file else {
            return;
        };
        let found = self.statement_book().and_then(|book| {
            book.preview_statement_lines(account, lines.clone())
                .map_err(|error| error.to_string())
        });
        if let Some(statement) = &mut self.statement {
            statement.refusal = found.as_ref().err().cloned();
            statement.phase = found.map_or(Phase::Choosing, Phase::Preview);
        }
        self.landing = true;
        cx.notify();
    }

    fn confirm_statement(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let (Some(account), Some(statement)) = (self.statement_account(), &self.statement) else {
            return;
        };
        let (Phase::Preview(preview), Some((path, lines))) = (&statement.phase, &statement.file)
        else {
            return;
        };
        if preview.inserted == 0 {
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let taken = self.statement_book().and_then(|book| {
            book.import_statement_lines(account, &name, lines.clone(), &journal::user())
                .map_err(|error| error.to_string())
        });
        if let Some(statement) = &mut self.statement {
            match taken {
                Ok(report) => {
                    statement.refusal = None;
                    statement.phase = Phase::Done(report);
                }
                Err(refusal) => statement.refusal = Some(refusal),
            }
        }
        self.landing = true;
        cx.notify();
    }

    pub(super) fn statement_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(doc_new::form_key(event, cx), Some(FormKey::Save)) {
            self.confirm_statement(cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub(super) fn statement_escape(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if doc_new::is_escape(event) {
            self.leave_statement(cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn statement_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let statement = self.statement.as_ref()?;
        let back = |variant, cx: &mut Context<Self>| {
            kit::button("statement-back", t("חזרה לבנק"), variant)
                .on_click(cx.listener(|this, _, _, cx| this.leave_statement(cx)))
        };
        let another = |label: &str, cx: &mut Context<Self>| {
            kit::button("statement-another", t(label), Variant::Standard)
                .on_click(cx.listener(|this, _, _, cx| this.choose_statement(cx)))
        };
        let buttons: Vec<Stateful<Div>> = match &statement.phase {
            Phase::Choosing => vec![back(Variant::Standard, cx)],
            Phase::Preview(report) => {
                let label = match report.inserted {
                    0 => "אין מה לקלוט".to_owned(),
                    1 => "קליטת שורה אחת".to_owned(),
                    n => format!("קליטת {} שורות", grouped(n)),
                };
                let take = if report.inserted > 0 {
                    kit::button("statement-take", t(&label), Variant::Primary)
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_statement(cx)))
                } else {
                    kit::disabled_button("statement-take", t(&label))
                };
                vec![
                    take,
                    another("בחירת קובץ אחר", cx),
                    back(Variant::Standard, cx),
                ]
            }
            Phase::Done(_) => vec![back(Variant::Primary, cx), another("קליטת קובץ נוסף", cx)],
        };
        Some(
            kit::row()
                .gap(px(th::S_8))
                .children(buttons)
                .into_any_element(),
        )
    }

    pub(super) fn statement_body(&self, cx: &mut Context<Self>) -> Div {
        let Some(statement) = &self.statement else {
            return div();
        };
        let title = match statement.phase {
            Phase::Choosing => "הקובץ לא נקלט",
            _ => "הקליטה לא בוצעה ודבר לא נשמר",
        };
        let refusal = statement
            .refusal
            .as_ref()
            .map(|why| kit::banner(Tone::Bad, t(title), Some(t(why))));
        let mut facts = vec![self.account_setting(statement, cx)];
        if let Some((path, _)) = &statement.file {
            facts.push(kit::setting(t("קובץ")).end(kit::value(file_name(path))));
        }
        let body = kit::groups()
            .children(refusal)
            .child(kit::group(t("קליטת דף בנק")).child(kit::stack(facts)));
        let body = match (&statement.phase, &statement.file) {
            (Phase::Choosing, _) => {
                let choose = kit::button("statement-file", t("בחירת קובץ"), Variant::Primary)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_statement(cx)));
                let why = "קובץ Excel או טקסט מופרד, עם תאריך, סכום או חובה וזכות, אסמכתא ותיאור";
                body.child(kit::empty_state(Icon::Document, t(why), Some(choose)))
            }
            (Phase::Preview(report), Some((_, lines))) => {
                let summary = format!(
                    "ייקלטו {} שורות, כבר קיימות {}, נדחו {}",
                    kit::ltr(grouped(report.inserted)),
                    kit::ltr(grouped(report.existing)),
                    kit::ltr(grouped(report.rejected.len())),
                );
                let said = "תצוגה מקדימה, דבר עוד לא נשמר";
                body.child(kit::banner(Tone::Neutral, t(&summary), Some(t(said))))
                    .children(rejected_group(report))
                    .children(lines_group(lines, report))
            }
            (Phase::Done(report), _) => {
                let summary = format!(
                    "נקלטו {} שורות, כבר קיימות {}, נדחו {}",
                    kit::ltr(grouped(report.inserted)),
                    kit::ltr(grouped(report.existing)),
                    kit::ltr(grouped(report.rejected.len())),
                );
                let intake = report
                    .intake
                    .map(|id| t(&format!("קליטה מספר {}", kit::ltr(id.to_string()))));
                body.child(kit::saved(t(&summary), intake))
                    .children(rejected_group(report))
            }
            (Phase::Preview(_), None) => body,
        };
        body.child(kit::note(t("Ctrl+Enter לקליטה, Esc חזרה לבנק")))
    }

    fn account_setting(&self, statement: &Statement, cx: &mut Context<Self>) -> Div {
        let row = kit::setting(t("חשבון בנק"));
        // A statement that was taken stays with the account that took it.
        if matches!(statement.phase, Phase::Done(_)) {
            let name = statement
                .accounts
                .get(statement.selected)
                .map_or_else(String::new, account_label);
            return row.end(kit::value(t(&name)));
        }
        let view = cx.entity();
        let labels = statement.accounts.iter().map(|c| t(&account_label(c)));
        let combo = kit::combo(
            "statement-account",
            kit::choices(labels),
            statement.selected,
            move |at, _, cx| {
                view.update(cx, |this, cx| {
                    if let Some(statement) = &mut this.statement {
                        statement.selected = at;
                    }
                    this.preview_statement(cx);
                    cx.notify();
                })
            },
        );
        row.end(div().w(px(360.)).child(combo))
    }

    /// `AUDEN_DIALOG=bank-preview|bank-duplicates|bank-refusal` on the demo company.
    pub(super) fn script_statement(&mut self, step: &str, cx: &mut Context<Self>) {
        if !std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1") {
            return;
        }
        let folder = self.db.parent().unwrap_or(Path::new("")).to_owned();
        let made = self
            .statement_book()
            .and_then(|book| sample(&book, &folder, step));
        match made {
            Ok((account, path)) => {
                self.start_statement(account, cx);
                self.read_statement(Ok(path), cx);
            }
            Err(error) => eprintln!("the statement sample was not made: {error}"),
        }
    }
}

fn rejected_group(report: &ImportReport) -> Option<Div> {
    if report.rejected.is_empty() {
        return None;
    }
    let rows = report
        .rejected
        .iter()
        .take(LISTED_ROWS)
        .map(|rejected| {
            vec![
                cell(data(&rejected.line.to_string())),
                cell(t(&rejected.reason.to_string())),
            ]
        })
        .collect();
    let more = report.rejected.len().saturating_sub(LISTED_ROWS);
    Some(
        kit::group(t("שורות שנדחו"))
            .child(kit::table(
                vec![t("שורה"), t("סיבה")],
                &[0.6, 6.],
                &[0],
                rows,
            ))
            .children((more > 0).then(|| kit::note(t(&format!("ועוד {} שורות", grouped(more)))))),
    )
}

fn lines_group(lines: &[StatementLine], report: &ImportReport) -> Option<Div> {
    let found = statuses(lines, &report.added);
    if found.is_empty() {
        return None;
    }
    let amount = |value: i64| {
        if value > 0 {
            kit::money(value).into_any_element()
        } else {
            div().into_any_element()
        }
    };
    let rows = found
        .iter()
        .take(LISTED_ROWS)
        .map(|&(line, entry, status)| {
            let (word, tone) = match status {
                LineStatus::New => ("חדשה", Tone::Ok),
                LineStatus::Existing => ("כבר קיימת", Tone::Warn),
            };
            vec![
                cell(data(&line.to_string())),
                kit::date(entry.value_date).into_any_element(),
                cell(t(&entry.description)),
                cell(data(&entry.reference)),
                amount(entry.amount.saturating_neg()),
                amount(entry.amount),
                kit::status(t(word), tone).into_any_element(),
            ]
        })
        .collect();
    let more = found.len().saturating_sub(LISTED_ROWS);
    Some(
        kit::group(t("שורות הקובץ"))
            .child(kit::table(
                ["שורה", "תאריך", "תיאור", "אסמכתא", "חובה", "זכות", "מצב"]
                    .map(t)
                    .to_vec(),
                &[0.6, 1.1, 2.2, 1.0, 1.0, 1.0, 1.2],
                &[0, 1, 4, 5],
                rows,
            ))
            .children((more > 0).then(|| kit::note(t(&format!("ועוד {} שורות", grouped(more)))))),
    )
}

/// A bank account on the demo company and a statement file for it.
fn sample(book: &BookDb, folder: &Path, step: &str) -> Result<(BankAccount, PathBuf), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    crate::bank::sample(book, "empty").map_err(|e| text(&e))?;
    let account = book
        .list_bank_accounts()
        .map_err(|e| text(&e))?
        .first()
        .ok_or_else(String::new)?
        .account;
    let today = chrono::Local::now().date_naive().format("%d/%m/%Y");
    let header = "תאריך ערך,חובה,זכות,אסמכתא,תיאור\n";
    let fee = format!("{today},18.90,,,עמלת ניהול חשבון\n");
    let transfer = format!("{today},,11700.00,88213,העברה נכנסת\n");
    let cheque = format!("{today},2340.00,,1001,שיק לספק\n");
    let csv = match step {
        "bank-refusal" => "סכום,תיאור\n100.00,הפקדה\n".to_owned(),
        "bank-duplicates" => {
            let held = folder.join("statement-held.csv");
            std::fs::write(&held, format!("{header}{fee}{transfer}")).map_err(|e| text(&e))?;
            let lines = statement::read(&held).map_err(|e| text(&e))?;
            book.import_statement_lines(account, "statement-held.csv", lines, &journal::user())
                .map_err(|e| text(&e))?;
            let broken = "31/02/2026,,50.00,7,תאריך שגוי\n";
            format!("{header}{fee}{transfer}{fee}{cheque}{broken}")
        }
        _ => format!("{header}{fee}{transfer}{cheque}"),
    };
    let path = folder.join("statement-sample.csv");
    std::fs::write(&path, csv).map_err(|e| text(&e))?;
    Ok((account, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(amount: i64) -> StatementEntry {
        StatementEntry {
            value_date: chrono::NaiveDate::from_ymd_opt(2026, 12, 30).unwrap(),
            amount,
            reference: String::new(),
            description: String::new(),
        }
    }

    #[test]
    fn of_equal_lines_the_earlier_are_the_held_ones() {
        let lines: Vec<StatementLine> = [-5, 7, -5]
            .into_iter()
            .enumerate()
            .map(|(at, amount)| StatementLine {
                line: at + 2,
                entry: Ok(entry(amount)),
            })
            .collect();
        let found = statuses(&lines, &[entry(7), entry(-5)]);
        let words: Vec<_> = found.iter().map(|&(line, _, s)| (line, s)).collect();
        assert_eq!(
            words,
            [
                (2, LineStatus::Existing),
                (3, LineStatus::New),
                (4, LineStatus::New)
            ]
        );
    }

    #[test]
    fn the_demo_statements_preview_duplicates_and_refuse() {
        for (step, counts) in [("bank-preview", (3, 0, 0)), ("bank-duplicates", (2, 2, 1))] {
            let dir = tempfile::tempdir().unwrap();
            let today = chrono::Local::now().date_naive();
            let source = crate::demo::create(dir.path(), today).unwrap();
            let book = crate::reports::open_book(&source.db, crate::demo::COMPANY).unwrap();
            let (account, path) = sample(&book, dir.path(), step).unwrap();
            let lines = statement::read(&path).unwrap();
            let report = book.preview_statement_lines(account, lines).unwrap();
            let found = (report.inserted, report.existing, report.rejected.len());
            assert_eq!(found, counts, "{step}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("no-date.csv");
        std::fs::write(&path, "סכום,תיאור\n100.00,הפקדה\n").unwrap();
        assert!(statement::read(&path).is_err());
    }
}
