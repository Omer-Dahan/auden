//! The journal of the open book (פקודות יומן): filter the entries, look at one with its debit
//! and credit sides, follow it to the document it came from, and type a new one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use auden_core::account::{Account, Side};
use auden_core::document::DocumentKind;
use auden_core::expense;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::money::{MAX_AMOUNT, format_agorot, parse_agorot};
use auden_core::vat::VatAccounts;
use auden_store::{
    BookDb, BusinessDb, EntryDetail, EntryEdit, EntryLock, FoundEntry, JournalFilter, Reversal,
    SourceKind, StoreError,
};
use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Window,
    div, prelude::*, px,
};

use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::theme as th;

mod actions;

pub(crate) use actions::user;

/// The most rows the list draws.
const SHOWN: usize = 200;

/// Where the source of an entry can be looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Document(i64),
    Receipts,
    Expenses,
    /// Back to the ledger line the entry was opened from.
    Ledger,
}

/// The filters above the list. An absent part does not narrow.
#[derive(Debug, Clone, Default)]
struct Wanted {
    filter: JournalFilter,
    status: Option<EntryStatus>,
}

/// The entries that pass, newest first.
fn find(book: &BookDb, wanted: &Wanted) -> Result<Vec<FoundEntry>, StoreError> {
    let mut found = book.find_entries(&wanted.filter)?;
    found.retain(|f| wanted.status.is_none_or(|s| f.entry.status == s));
    found.reverse();
    Ok(found)
}

/// The issued document an entry, or the cancellation of one, was posted for.
fn source_link(book: &BookDb, detail: &EntryDetail) -> Result<Option<Event>, StoreError> {
    let reference = detail.entry.reference.trim_start_matches("ביטול ");
    Ok(match detail.source.kind {
        SourceKind::Manual | SourceKind::Bank => None,
        SourceKind::Receipt => Some(Event::Receipts),
        SourceKind::Document if reference == expense::LABEL => Some(Event::Expenses),
        SourceKind::Document => {
            let Some(kind) = DocumentKind::ALL
                .into_iter()
                .find(|k| k.label() == reference)
            else {
                return Ok(None);
            };
            let (Some(first), Some(last)) = (
                NaiveDate::from_ymd_opt(0, 1, 1),
                NaiveDate::from_ymd_opt(9999, 12, 31),
            ) else {
                return Ok(None);
            };
            book.list_documents(kind, first, last)?
                .into_iter()
                .find(|d| d.number == Some(detail.entry.number))
                .map(|d| Event::Document(d.id))
        }
    })
}

/// The entry being looked at.
struct Shown {
    detail: EntryDetail,
    link: Option<Event>,
}

struct Loaded {
    accounts: Vec<(u32, String)>,
    found: Vec<FoundEntry>,
    names: HashMap<u32, String>,
    /// The book has no entry at all, whatever the filters say.
    empty: bool,
    /// The locked months, `YYYY-MM`.
    closed: BTreeSet<String>,
}

impl Loaded {
    fn account(&self, code: u32) -> String {
        let name = self.names.get(&code).map_or("", String::as_str);
        format!("{} {name}", ltr(code.to_string()))
    }

    /// The first account of a side, and how many more share it.
    fn side(&self, entry: &JournalEntry, side: Side) -> String {
        let mut lines = entry.lines.iter().filter(|l| l.side == side);
        let Some(first) = lines.next() else {
            return String::new();
        };
        match lines.count() {
            0 => self.account(first.account),
            more => format!(
                "{} ועוד {}",
                self.account(first.account),
                ltr(more.to_string())
            ),
        }
    }
}

fn total(lines: &[JournalLine], side: Side) -> i64 {
    let amounts = lines.iter().filter(|l| l.side == side).map(|l| l.amount);
    amounts.sum()
}

pub struct Journal {
    db: PathBuf,
    book: Option<String>,
    loaded: Result<Loaded, String>,
    from: Entity<Field>,
    to: Entity<Field>,
    text: Entity<Field>,
    amount: Entity<Field>,
    account: Option<u32>,
    picker: Entity<AccountPicker>,
    /// 0 is every source, then `SourceKind::ALL` in order.
    source: usize,
    /// 0 is every status, then draft and open.
    status: usize,
    shown: Option<Result<Shown, String>>,
    /// The entry shown was opened from the ledger, so leaving it goes back there.
    from_ledger: bool,
    rows: kit::RowNav,
    /// The entry being typed. It stays while the user looks at other pages.
    form: Option<Form>,
    /// Drafts marked for posting together.
    selected: BTreeSet<i64>,
    /// The dialog of an action that needs a reason.
    asking: Option<actions::Asking>,
    /// Drafts waiting for the answer to "post them?".
    posting: Option<Vec<i64>>,
    /// Why the last posting was refused.
    refused: Option<String>,
    dialog_focus: FocusHandle,
    ok: FocusHandle,
    cancel: FocusHandle,
}

impl EventEmitter<Event> for Journal {}

const STATUSES: [EntryStatus; 2] = [EntryStatus::Draft, EntryStatus::Open];

fn new_field(latin: bool, cx: &mut Context<Journal>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    // Typing changes the list.
    cx.observe(&field, |this, _, cx| {
        this.reload(cx);
        cx.notify();
    })
    .detach();
    field
}

impl Journal {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let picker = cx.new(|cx| AccountPicker::new("כל החשבונות", cx));
        cx.subscribe(&picker, |this, _, &Picked(code), cx| {
            this.account = code;
            this.reload(cx);
            cx.notify();
        })
        .detach();
        let mut this = Journal {
            db,
            book,
            loaded: Err(String::new()),
            from: new_field(true, cx),
            to: new_field(true, cx),
            text: new_field(false, cx),
            amount: new_field(true, cx),
            account: None,
            picker,
            source: 0,
            status: 0,
            shown: None,
            from_ledger: false,
            rows: Default::default(),
            form: None,
            selected: BTreeSet::new(),
            asking: None,
            posting: None,
            refused: None,
            dialog_focus: cx.focus_handle(),
            ok: cx.focus_handle(),
            cancel: cx.focus_handle(),
        };
        this.this_month(cx);
        this.reload(cx);
        this
    }

    /// The list opens on the current month.
    fn this_month(&self, cx: &mut Context<Self>) {
        let today = chrono::Local::now().date_naive();
        let first = today.with_day(1).unwrap_or(today);
        self.from.update(cx, |f, cx| f.set(&day(first), cx));
    }

    fn open(&self) -> Result<Option<BookDb>, StoreError> {
        let Some(number) = self.book.as_deref() else {
            return Ok(None);
        };
        BusinessDb::open(&self.db)?
            .open_book(&number.parse()?)
            .map(Some)
    }

    fn wanted(&self, cx: &Context<Self>) -> Wanted {
        // A part that is still being typed does not narrow.
        let date = |field: &Entity<Field>| parse_day(field.read(cx).text()).ok().flatten();
        let text = self.text.read(cx).text().trim();
        Wanted {
            filter: JournalFilter {
                from: date(&self.from),
                to: date(&self.to),
                account: self.account,
                text: (!text.is_empty()).then(|| text.to_owned()),
                amount: parse_agorot(self.amount.read(cx).text()).ok(),
                source: self.source.checked_sub(1).map(|i| SourceKind::ALL[i]),
            },
            status: self.status.checked_sub(1).map(|i| STATUSES[i]),
        }
    }

    fn read(&self, wanted: Wanted) -> Result<Loaded, StoreError> {
        let mut loaded = Loaded {
            accounts: Vec::new(),
            found: Vec::new(),
            names: HashMap::new(),
            empty: true,
            closed: BTreeSet::new(),
        };
        let Some(book) = self.open()? else {
            return Ok(loaded);
        };
        for account in book.list_accounts()? {
            loaded.names.insert(account.code, account.name.clone());
            loaded.accounts.push((account.code, account.name));
        }
        loaded.closed = book.closed_months()?;
        // A range that ends before it starts matches nothing.
        let (from, to) = (wanted.filter.from, wanted.filter.to);
        if !matches!((from, to), (Some(from), Some(to)) if from > to) {
            loaded.found = find(&book, &wanted)?;
        }
        loaded.empty = loaded.found.is_empty() && find(&book, &Wanted::default())?.is_empty();
        Ok(loaded)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted(cx);
        self.loaded = self.read(wanted).map_err(|e| e.to_string());
        // Only what is still listed as a draft stays marked.
        let listed: BTreeSet<i64> = self
            .loaded
            .iter()
            .flat_map(|l| l.found.iter().take(SHOWN))
            .filter(|f| actions::markable(f))
            .map(|f| f.id)
            .collect();
        self.selected.retain(|id| listed.contains(id));
        let accounts = self.loaded.as_ref().map(|l| l.accounts.clone());
        let (accounts, account) = (accounts.unwrap_or_default(), self.account);
        self.picker
            .update(cx, |picker, cx| picker.show(accounts, account, cx));
        let facts = self.form.is_some().then(|| self.open());
        if let (Some(Ok(Some(book))), Some(form)) = (facts, &mut self.form)
            && let Ok(facts) = read_facts(&book)
        {
            form.facts = facts;
            form.offer_accounts(cx);
        }
    }

    /// Back to the list, read again.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.from_ledger = false;
        self.asking = None;
        self.posting = None;
        self.refused = None;
        self.reload(cx);
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.form = None;
        self.selected.clear();
        self.clear(cx);
        self.this_month(cx);
        self.visit(cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.account = None;
        self.source = 0;
        self.status = 0;
        for field in [&self.from, &self.to, &self.text, &self.amount] {
            field.update(cx, |f, cx| f.set("", cx));
        }
        self.reload(cx);
        cx.notify();
    }

    fn show(&mut self, id: i64, cx: &mut Context<Self>) {
        kit::close_menu();
        let read = || -> Result<Option<Shown>, StoreError> {
            let Some(book) = self.open()? else {
                return Ok(None);
            };
            let detail = book.entry_detail(id)?;
            let link = source_link(&book, &detail)?;
            Ok(Some(Shown { detail, link }))
        };
        self.shown = read().map_err(|e| e.to_string()).transpose();
        cx.notify();
    }

    /// Whether a form holds something that leaving it would lose.
    pub fn unsaved(&self, cx: &gpui::App) -> bool {
        self.form.as_ref().is_some_and(|form| form.dirty(cx))
    }

    /// The entry of a ledger line. An untouched form gives way to it.
    pub fn show_from_ledger(&mut self, id: i64, cx: &mut Context<Self>) {
        self.form = None;
        self.from_ledger = true;
        self.show(id, cx);
    }

    /// Back from an entry to where it was opened from.
    fn leave_entry(&mut self, cx: &mut Context<Self>) {
        if self.from_ledger {
            cx.emit(Event::Ledger);
        }
        self.visit(cx);
    }

    /// `AUDEN_DIALOG=detail`: the newest entry of a document, for screenshots.
    pub fn show_first(&mut self, cx: &mut Context<Self>) {
        let wanted = Wanted {
            filter: JournalFilter {
                source: Some(SourceKind::Document),
                ..Default::default()
            },
            status: None,
        };
        let id = self
            .open()
            .ok()
            .flatten()
            .and_then(|book| find(&book, &wanted).ok())
            .and_then(|found| found.first().map(|f| f.id));
        if let Some(id) = id {
            self.show(id, cx);
        }
    }

    /// `AUDEN_DIALOG=closed|closed-detail`: the current month locked, for screenshots. It writes
    /// to the book, so `main` asks for it on sample data only.
    pub fn show_closed(&mut self, detail: bool, cx: &mut Context<Self>) {
        let today = chrono::Local::now().date_naive();
        if let Ok(Some(book)) = self.open()
            && let Err(error) = book.close_month(today)
        {
            self.refused = Some(error.to_string());
        }
        self.reload(cx);
        if detail {
            self.show_first(cx);
        }
        cx.notify();
    }

    /// `AUDEN_DIALOG=picker|picker-search`: the account picker open, for screenshots.
    pub fn show_picker(&mut self, search: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.update(cx, |picker, cx| {
            picker.open(window, cx);
            if search {
                picker.type_search("בנק", cx);
            }
        });
    }

    /// The list and an entry keep their own scroll positions.
    pub fn scroll_id(&self) -> &'static str {
        match (&self.form, &self.shown) {
            (Some(_), _) => "journal-new",
            (None, Some(_)) => "journal-entry",
            (None, None) => "journal",
        }
    }

    /// The buttons beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(form) = &self.form {
            return Some(self.form_actions(form, cx).into_any_element());
        }
        if self.shown.is_none() {
            // With no entry yet the empty state holds the screen's one action.
            self.loaded.as_ref().ok().filter(|l| !l.empty)?;
            let new = kit::button("journal-new", t("פקודה חדשה"), Variant::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.start_new(None, window, cx)));
            return Some(new.into_any_element());
        }
        let label = if self.from_ledger {
            "חזרה לכרטסת"
        } else {
            "חזרה לרשימה"
        };
        let back = kit::button("journal-back", t(label), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.leave_entry(cx)));
        Some(back.into_any_element())
    }

    /// The row in focus and whether a record is open, for the keystroke tests.
    #[cfg(test)]
    pub fn row_focus(&self, window: &gpui::Window) -> (Option<i64>, bool) {
        (self.rows.focused(window), self.shown.is_some())
    }

    /// Whether the listed entry of this reference is a draft, and its debit total.
    #[cfg(test)]
    pub fn listed(&self, reference: &str) -> Option<(bool, i64)> {
        let loaded = self.loaded.as_ref().ok()?;
        let found = loaded
            .found
            .iter()
            .find(|f| f.entry.reference == reference)?;
        let draft = found.entry.status == EntryStatus::Draft;
        Some((draft, total(&found.entry.lines, Side::Debit)))
    }

    /// The page body.
    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return kit::no_business(Icon::Book, "פקודות היומן יופיעו אחרי בחירת עסק");
        }
        let failed =
            |error: &str| kit::banner(Tone::Bad, t("לא הצלחנו לקרוא את היומן"), Some(t(error)));
        let loaded = match &self.loaded {
            Ok(loaded) => loaded,
            Err(error) => return failed(error),
        };
        if let Some(form) = &self.form {
            return self.form_body(form, cx);
        }
        match &self.shown {
            Some(Ok(shown)) => detail(loaded, shown, self.refused.as_deref(), cx),
            Some(Err(error)) => failed(error),
            None if loaded.empty => {
                let first = kit::button("journal-first", t("פקודה חדשה"), Variant::Primary)
                    .on_click(cx.listener(|this, _, window, cx| this.start_new(None, window, cx)));
                kit::empty_state(Icon::Book, t("עדיין אין פקודות יומן"), Some(first))
            }
            None => self.list(loaded, cx),
        }
    }

    fn filters(&self, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let combo = |id: &'static str,
                     labels: Vec<gpui::SharedString>,
                     selected: usize,
                     pick: fn(&mut Self, usize)| {
            let view = view.clone();
            div().child(kit::combo(
                id,
                kit::choices(labels),
                selected,
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        pick(this, i);
                        this.reload(cx);
                        cx.notify();
                    })
                },
            ))
        };
        let input = |label: &str, width: f32, error: Option<String>, field: &Entity<Field>| {
            let error = error.map(|e| kit::small(t(&e)).text_color(th::danger()));
            kit::labelled(label, div().w(px(width)).child(field.clone())).children(error)
        };
        let date_error = |field: &Entity<Field>| parse_day(field.read(cx).text()).err();
        let typed = self.amount.read(cx).text().trim();
        let amount_error =
            (!typed.is_empty() && parse_agorot(typed).is_err()).then(|| "סכום לא תקין".to_owned());

        let mut sources = vec![t("כל המקורות")];
        sources.extend(SourceKind::ALL.map(|k| t(k.label())));
        let mut statuses = vec![t("כל המצבים")];
        statuses.extend(STATUSES.map(|s| t(status_label(s))));

        let first = kit::filter_bar()
            .child(input("מתאריך", 130., date_error(&self.from), &self.from))
            .child(input("עד תאריך", 130., date_error(&self.to), &self.to))
            .child(input("אסמכתא או תיאור", 200., None, &self.text))
            .child(input("סכום", 120., amount_error, &self.amount));
        let second = kit::filter_bar()
            .child(kit::labelled("חשבון", div().child(self.picker.clone())))
            .child(kit::labelled(
                "מקור",
                combo("journal-source", sources, self.source, |this, i| {
                    this.source = i
                }),
            ))
            .child(kit::labelled(
                "מצב",
                combo("journal-status", statuses, self.status, |this, i| {
                    this.status = i
                }),
            ));
        div().w_full().child(kit::card().child(first).child(second))
    }

    fn list(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let filters = self.filters(cx);
        let found = if loaded.found.is_empty() {
            let clear = kit::clear_filter("journal-clear")
                .on_click(cx.listener(|this, _, _, cx| this.clear(cx)));
            kit::no_results(t("אין פקודות שמתאימות לסינון"), clear)
        } else {
            let listed = loaded.found.iter().take(SHOWN);
            let ids: Vec<i64> = listed.clone().map(|f| f.id).collect();
            let nav = self.rows.rows(&ids, cx);
            let rows = nav.into_iter().zip(listed).map(|(nav, f)| {
                let cells = self.row(loaded, f, nav.is_current(), cx);
                (nav, cells)
            });
            let rows = rows.collect();
            let mut headers = ["תאריך", "אסמכתא", "תיאור", "חובה", "זכות", "סכום"]
                .map(t)
                .to_vec();
            headers.push("".into());
            let view = cx.entity();
            kit::table_nav(
                headers,
                &[1.1, 1.2, 1.7, 1.4, 1.4, 1.2, 1.],
                &[0, 5],
                rows,
                move |id, _, cx| view.update(cx, |this, cx| this.show(id, cx)),
            )
        };
        let count = loaded.found.len();
        let more = (count > SHOWN).then(|| {
            kit::small(t(&format!(
                "מוצגות {} הפקודות האחרונות מתוך {}. צמצום הסינון יציג את השאר.",
                ltr(SHOWN.to_string()),
                ltr(count.to_string())
            )))
        });
        kit::groups()
            .child(filters)
            .children(self.refusal())
            .children(self.bulk_bar(loaded, cx))
            .child(found)
            .children(more)
    }

    fn row(
        &self,
        loaded: &Loaded,
        found: &FoundEntry,
        current: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let entry = &found.entry;
        let id = found.id;
        // With an account picked, the figure is that account's part and its side.
        let amount = match self.account {
            None => kit::money(total(&entry.lines, Side::Debit)),
            Some(code) => {
                let own: Vec<JournalLine> = entry
                    .lines
                    .iter()
                    .filter(|l| l.account == code)
                    .copied()
                    .collect();
                let net = total(&own, Side::Debit) - total(&own, Side::Credit);
                let side = if net < 0 { Side::Credit } else { Side::Debit };
                kit::col()
                    .items_end()
                    .child(kit::money(net.abs()))
                    .child(kit::small(t(side.label())))
            }
        };
        let mut notes: Vec<String> = entry.lines.iter().flat_map(imported_notes).collect();
        notes.sort();
        notes.dedup();
        let description = kit::col()
            .child(t(&entry.description))
            .children((!notes.is_empty()).then(|| kit::small(t(&notes.join(" · ")))))
            .children(
                (entry.status == EntryStatus::Draft)
                    .then(|| kit::status(t(status_label(entry.status)), Tone::Warn)),
            )
            .children(source_mark(found.source.kind))
            .children(
                loaded
                    .closed
                    .contains(&entry.date.format("%Y-%m").to_string())
                    .then(closed_mark),
            );
        let view = kit::button(("journal-view", id as u64), t("צפייה"), Variant::Subtle)
            .tab_stop(current)
            .on_click(cx.listener(move |this, _, _, cx| this.show(id, cx)));
        vec![
            kit::date(entry.date).into_any_element(),
            div().child(t(&reference(entry))).into_any_element(),
            description.into_any_element(),
            div()
                .child(t(&loaded.side(entry, Side::Debit)))
                .into_any_element(),
            div()
                .child(t(&loaded.side(entry, Side::Credit)))
                .into_any_element(),
            amount.into_any_element(),
            kit::row()
                .items_center()
                .gap(px(th::S_8))
                .children(self.mark_box(found, current, cx))
                .child(view)
                .into_any_element(),
        ]
    }
}

fn status_label(status: EntryStatus) -> &'static str {
    match status {
        EntryStatus::Draft => "טיוטה",
        EntryStatus::Open => "סופית",
    }
}

/// The mark of an entry that a source record wrote.
fn source_mark(kind: SourceKind) -> Option<Div> {
    let from = match kind {
        SourceKind::Manual => return None,
        SourceKind::Document => "ממסמך",
        SourceKind::Receipt => "מקבלה",
        SourceKind::Bank => "מהבנק",
    };
    let icon = kit::icon(Icon::Document, 14., th::subtle());
    let row = kit::row().items_center().gap(px(th::S_4));
    Some(row.child(icon).child(kit::small(t(from))))
}

/// The mark of an entry dated in a locked month.
fn closed_mark() -> Div {
    kit::row().child(kit::status(t("חודש סגור"), Tone::Neutral))
}

fn reference(entry: &JournalEntry) -> String {
    format!("{} ({})", entry.reference, ltr(entry.number.to_string()))
}

/// One entry: what it is and where it came from, then debit beside credit.
fn detail(loaded: &Loaded, shown: &Shown, refused: Option<&str>, cx: &mut Context<Journal>) -> Div {
    let entry = &shown.detail.entry;
    let value = |label: &str, value: gpui::SharedString| {
        kit::setting(t(label)).end(kit::para(value).text_color(th::ink()))
    };
    let source = &shown.detail.source;
    let origin = match &source.name {
        Some(name) => kit::setting(t("מקור"))
            .icon(Icon::Document)
            .sub(t(&actions::owned_note(source.kind, name))),
        None => kit::setting(t("מקור")).sub(t("פקודה שנרשמה ידנית")),
    };
    let origin = match shown.link {
        Some(event) => {
            let label = match event {
                Event::Document(_) => "מעבר למסמך",
                Event::Receipts => "מעבר לקבלות",
                Event::Expenses => "מעבר לחשבוניות הוצאה",
                Event::Ledger => "חזרה לכרטסת",
            };
            let go = kit::button("journal-source-link", t(label), Variant::Standard)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(event)));
            origin.end(go)
        }
        None => origin.end(kit::para(t(source.kind.label()))),
    };
    let tone = match entry.status {
        EntryStatus::Draft => Tone::Warn,
        EntryStatus::Open => Tone::Neutral,
    };
    let mut header = vec![
        kit::setting(t(&reference(entry)))
            .icon(Icon::Book)
            .end(kit::status(t(status_label(entry.status)), tone)),
        value("תאריך", ltr(day(entry.date)).into()),
        value("תיאור", t(&entry.description)),
        origin,
    ];
    // A lock of the source is already told by the source row.
    for lock in &shown.detail.locks {
        if !matches!(lock, EntryLock::Source(_) | EntryLock::Reversed(_)) {
            header.push(value("נעילה", t(&lock.message())));
        }
    }
    if let Some(reversal) = shown.detail.reversal {
        let text = match reversal {
            Reversal::Reversed => "בוטלה בסטורנו",
            Reversal::Storno => "פקודת סטורנו",
        };
        header.push(value("ביטול", t(text)));
    }

    let column = |side: Side| {
        let mut rows = Vec::new();
        for line in entry.lines.iter().filter(|l| l.side == side) {
            let project = line
                .project
                .map(|code| format!("פרויקט {}", ltr(code.to_string())));
            let notes: Vec<String> = project.into_iter().chain(imported_notes(line)).collect();
            let notes = (!notes.is_empty()).then(|| t(&notes.join(" · ")));
            rows.push(
                kit::setting(t(&loaded.account(line.account)))
                    .sub(notes)
                    .end(kit::money(line.amount)),
            );
        }
        let sum = ltr(ils(total(&entry.lines, side)));
        rows.push(kit::setting(t("סה\"כ")).end(kit::strong(sum)));
        kit::group(t(side.label()))
            .flex_1()
            .min_w(px(0.))
            .child(kit::stack(rows))
    };
    let sides = kit::row()
        .items_start()
        .gap(px(th::S_16))
        .child(column(Side::Debit))
        .child(column(Side::Credit));

    let refused = refused.map(actions::refusal_banner);
    kit::groups()
        .children(refused)
        .child(kit::stack(header))
        .child(sides)
        .children(actions::buttons(&shown.detail, cx))
}

// ---------------------------------------------------------------- entry form

/// What an import filled in on a line. The form does not show it for typing, only keeps it.
#[derive(Clone, Default, PartialEq)]
struct Imported {
    value_date: Option<NaiveDate>,
    second_reference: Option<String>,
    sort_code: Option<u32>,
}

/// The imported values a line has, each with its label.
fn imported_notes(line: &JournalLine) -> Vec<String> {
    let value_date = line
        .value_date
        .map(|date| format!("תאריך ערך {}", ltr(day(date))));
    let reference = line
        .second_reference
        .as_ref()
        .map(|reference| format!("אסמכתא 2 {}", ltr(reference.clone())));
    let sort_code = line
        .sort_code
        .map(|code| format!("קוד מיון {}", ltr(code.to_string())));
    [value_date, reference, sort_code]
        .into_iter()
        .flatten()
        .collect()
}

/// One row as typed.
#[derive(Clone, Default, PartialEq)]
struct LineText {
    account: Option<u32>,
    /// Not typed in the form, carried over from the entry being changed.
    project: Option<u32>,
    imported: Imported,
    debit: String,
    credit: String,
}

impl LineText {
    fn blank(&self) -> bool {
        self.account.is_none() && self.debit.trim().is_empty() && self.credit.trim().is_empty()
    }

    /// The side and amount that were typed, `None` while both boxes are empty.
    fn amount(&self) -> Result<Option<(Side, i64)>, &'static str> {
        let (side, typed) = match (self.debit.trim(), self.credit.trim()) {
            ("", "") => return Ok(None),
            (debit, "") => (Side::Debit, debit),
            ("", credit) => (Side::Credit, credit),
            _ => return Err("שורה היא בחובה או בזכות, לא בשניהם"),
        };
        match parse_agorot(typed) {
            Ok(0) => Err("הסכום חייב להיות גדול מאפס"),
            Ok(amount) if amount > MAX_AMOUNT => Err("סכום גדול מהמותר"),
            Ok(amount) => Ok(Some((side, amount))),
            Err(_) => Err("סכום לא תקין"),
        }
    }
}

/// Debit and credit of the rows that can already be read.
fn sums<'a>(lines: impl IntoIterator<Item = &'a LineText>) -> (i64, i64) {
    let mut sums = (0_i64, 0_i64);
    for line in lines {
        match line.amount() {
            Ok(Some((Side::Debit, amount))) => sums.0 = sums.0.saturating_add(amount),
            Ok(Some((Side::Credit, amount))) => sums.1 = sums.1.saturating_add(amount),
            _ => {}
        }
    }
    sums
}

/// What the balance line says, and whether the two sides agree.
fn balance_message(lines: &[LineText]) -> (String, bool) {
    let (debit, credit) = sums(lines);
    let missing = |side: &str, amount| format!("חסר {side} {}", ltr(ils(amount)));
    if debit > credit {
        (missing("בזכות", debit - credit), false)
    } else if credit > debit {
        (missing("בחובה", credit - debit), false)
    } else if debit == 0 {
        ("עוד לא הוקלדו סכומים".to_owned(), false)
    } else {
        ("הפקודה מאוזנת".to_owned(), true)
    }
}

/// What row `index` needs on `side` for the entry to balance, if it needs anything there.
fn completion(lines: &[LineText], index: usize, side: Side) -> Option<i64> {
    let others = lines.iter().enumerate().filter(|&(i, _)| i != index);
    let (debit, credit) = sums(others.map(|(_, line)| line));
    let need = match side {
        Side::Debit => credit - debit,
        Side::Credit => debit - credit,
    };
    (need > 0).then_some(need)
}

/// The number after the last one the reference has.
fn next_free(taken: &[(String, u32)], reference: &str) -> u32 {
    let used = taken
        .iter()
        .filter(|t| t.0 == reference.trim())
        .map(|t| t.1);
    used.max().unwrap_or(0).saturating_add(1)
}

/// The entry form as typed.
struct Draft {
    date: String,
    reference: String,
    /// Empty takes the next free number of the reference.
    number: String,
    description: String,
    lines: Vec<LineText>,
}

/// Why the form cannot be saved yet.
#[derive(Debug, Default)]
struct Problems {
    date: Option<String>,
    number: Option<String>,
    /// One for every row.
    lines: Vec<Option<String>>,
    /// What is still to be filled in.
    missing: Vec<String>,
}

impl Draft {
    fn check(
        &self,
        taken: &[(String, u32)],
        status: EntryStatus,
    ) -> Result<JournalEntry, Problems> {
        let mut problems = Problems::default();
        let date = match parse_day(&self.date) {
            Ok(Some(date)) => Some(date),
            Ok(None) => {
                problems.missing.push("תאריך".to_owned());
                None
            }
            Err(e) => {
                problems.date = Some(e);
                None
            }
        };
        let reference = self.reference.trim();
        if reference.is_empty() {
            problems.missing.push("אסמכתא".to_owned());
        }
        let free = next_free(taken, reference);
        let number = match self.number.trim() {
            "" => Some(free),
            typed => match typed.parse::<u32>() {
                Ok(number) if number > 0 => {
                    if taken.iter().any(|t| t.0 == reference && t.1 == number) {
                        problems.number = Some(format!(
                            "המספר תפוס באסמכתא הזאת, הפנוי הבא הוא {}",
                            ltr(free.to_string())
                        ));
                    }
                    Some(number)
                }
                _ => {
                    problems.number = Some("מספר שלם וחיובי".to_owned());
                    None
                }
            },
        };
        let mut lines = Vec::new();
        for (index, text) in self.lines.iter().enumerate() {
            let mut error = None;
            if !text.blank() {
                let row = ltr((index + 1).to_string());
                match (text.account, text.amount()) {
                    (_, Err(e)) => error = Some(e.to_owned()),
                    (None, _) => problems.missing.push(format!("חשבון בשורה {row}")),
                    (_, Ok(None)) => problems.missing.push(format!("סכום בשורה {row}")),
                    (Some(account), Ok(Some((side, amount)))) => lines.push(JournalLine {
                        account,
                        side,
                        amount,
                        project: text.project,
                        value_date: text.imported.value_date,
                        second_reference: text.imported.second_reference.clone(),
                        sort_code: text.imported.sort_code,
                    }),
                }
            }
            problems.lines.push(error);
        }
        if self.lines.iter().filter(|l| !l.blank()).count() < 2 {
            problems.missing.push("לפחות שתי שורות".to_owned());
        }
        let clean = problems.date.is_none()
            && problems.number.is_none()
            && problems.missing.is_empty()
            && problems.lines.iter().all(Option::is_none);
        match (date, number) {
            (Some(date), Some(number)) if clean && balance_message(&self.lines).1 => {
                Ok(JournalEntry {
                    date,
                    reference: reference.to_owned(),
                    number,
                    description: self.description.trim().to_owned(),
                    status,
                    lines,
                })
            }
            _ => Err(problems),
        }
    }
}

/// What the form needs from the book.
#[derive(Default)]
struct Facts {
    accounts: Vec<Account>,
    /// Sort codes of sales and of inputs.
    taxed: HashSet<u32>,
    vat: VatAccounts,
    /// Reference and number of every stored entry.
    taken: Vec<(String, u32)>,
    /// The entry recorded last, for F12.
    previous: Option<JournalEntry>,
}

fn read_facts(book: &BookDb) -> Result<Facts, StoreError> {
    let taxed = book.list_sort_codes()?;
    let entries = book.find_entries(&JournalFilter::default())?;
    Ok(Facts {
        accounts: book.list_accounts()?,
        taxed: taxed
            .into_iter()
            .filter(|s| s.class.is_taxed())
            .map(|s| s.code)
            .collect(),
        vat: book.vat_accounts()?,
        taken: entries
            .iter()
            .map(|f| (f.entry.reference.clone(), f.entry.number))
            .collect(),
        previous: entries.into_iter().max_by_key(|f| f.id).map(|f| f.entry),
    })
}

/// What looks wrong but does not stop the save.
fn warnings(draft: &Draft, facts: &Facts, today: NaiveDate) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Ok(Some(date)) = parse_day(&draft.date) {
        if date > today {
            warnings.push("התאריך עתידי".to_owned());
        }
        if date.year() != today.year() {
            warnings.push("התאריך אינו בשנה הנוכחית".to_owned());
        }
    }
    let used: Vec<&Account> = draft
        .lines
        .iter()
        .filter_map(|l| facts.accounts.iter().find(|a| Some(a.code) == l.account))
        .collect();
    let mut unsorted: Vec<String> = Vec::new();
    for account in used.iter().filter(|a| a.sort_code.is_none()) {
        let code = ltr(account.code.to_string());
        if !unsorted.contains(&code) {
            unsorted.push(code);
        }
    }
    if !unsorted.is_empty() {
        warnings.push(format!("חשבון בלי קוד מיון: {}", unsorted.join(", ")));
    }
    let vat = [facts.vat.output, facts.vat.input];
    let has_vat = used.iter().any(|a| vat.contains(&Some(a.code)));
    let has_base = used
        .iter()
        .any(|a| a.sort_code.is_some_and(|c| facts.taxed.contains(&c)));
    if has_vat && !has_base {
        warnings.push("יש שורת מע\"מ בלי שורת מכירות או תשומות".to_owned());
    }
    warnings
}

/// A box of the form, for F12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Date,
    Reference,
    Description,
    Account(usize),
    Debit(usize),
    Credit(usize),
}

#[derive(Debug, PartialEq, Eq)]
enum Copied {
    Text(String),
    Account(u32),
}

/// F12: the same box of the row above, or of the entry recorded last for the header and the
/// first row.
fn copied(draft: &Draft, previous: Option<&JournalEntry>, cell: Cell) -> Option<Copied> {
    let text = |text: String| (!text.is_empty()).then_some(Copied::Text(text));
    let earlier = |index: usize| match index.checked_sub(1) {
        Some(above) => draft.lines.get(above).cloned(),
        None => previous?.lines.first().map(|line| {
            let amount = |side| {
                let amount = (line.side == side).then(|| format_agorot(line.amount));
                amount.unwrap_or_default()
            };
            LineText {
                account: Some(line.account),
                project: None,
                imported: Imported::default(),
                debit: amount(Side::Debit),
                credit: amount(Side::Credit),
            }
        }),
    };
    match cell {
        Cell::Date => text(day(previous?.date)),
        Cell::Reference => text(previous?.reference.clone()),
        Cell::Description => text(previous?.description.clone()),
        Cell::Account(i) => earlier(i)?.account.map(Copied::Account),
        Cell::Debit(i) => text(earlier(i)?.debit),
        Cell::Credit(i) => text(earlier(i)?.credit),
    }
}

struct LineFields {
    /// Keeps element ids stable when a row above is removed.
    id: u64,
    account: Option<u32>,
    project: Option<u32>,
    imported: Imported,
    picker: Entity<AccountPicker>,
    debit: Entity<Field>,
    credit: Entity<Field>,
}

struct Form {
    date: Entity<Field>,
    reference: Entity<Field>,
    number: Entity<Field>,
    description: Entity<Field>,
    lines: Vec<LineFields>,
    next_line: u64,
    facts: Facts,
    /// What the last save recorded.
    saved: Option<String>,
    failed: Option<String>,
    /// Cancel was pressed once on a form with something in it.
    leaving: bool,
    /// Set when the form changes a stored entry and does not record a new one.
    change: Option<actions::Change>,
}

impl Form {
    fn draft(&self, cx: &gpui::App) -> Draft {
        let text = |field: &Entity<Field>| field.read(cx).text().to_owned();
        Draft {
            date: text(&self.date),
            reference: text(&self.reference),
            number: text(&self.number),
            description: text(&self.description),
            lines: self
                .lines
                .iter()
                .map(|l| LineText {
                    account: l.account,
                    project: l.project,
                    imported: l.imported.clone(),
                    debit: text(&l.debit),
                    credit: text(&l.credit),
                })
                .collect(),
        }
    }

    /// Something was typed that leaving would lose.
    fn dirty(&self, cx: &gpui::App) -> bool {
        let draft = self.draft(cx);
        if let Some(change) = &self.change {
            return change.touched(&draft, cx);
        }
        let header = [&draft.reference, &draft.number, &draft.description];
        header.iter().any(|t| !t.is_empty()) || draft.lines.iter().any(|l| !l.blank())
    }

    fn offer_accounts(&self, cx: &mut Context<Journal>) {
        let accounts = self.facts.accounts.iter();
        let accounts: Vec<(u32, String)> = accounts.map(|a| (a.code, a.name.clone())).collect();
        for line in &self.lines {
            let (accounts, account) = (accounts.clone(), line.account);
            line.picker
                .update(cx, |picker, cx| picker.show(accounts, account, cx));
        }
    }
}

fn form_field(latin: bool, text: &str, cx: &mut Context<Journal>) -> Entity<Field> {
    let field = cx.new(|cx| Field::new(latin, cx));
    field.update(cx, |f, cx| f.set(text, cx));
    // Typing changes the balance line and the hints.
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Journal {
    fn start_new(&mut self, date: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        let facts = self.open().and_then(|book| {
            let Some(book) = book else {
                return Ok(Facts::default());
            };
            read_facts(&book)
        });
        let facts = match facts {
            Ok(facts) => facts,
            Err(e) => {
                self.loaded = Err(e.to_string());
                return cx.notify();
            }
        };
        let date = date.unwrap_or_else(|| day(chrono::Local::now().date_naive()));
        self.shown = None;
        self.form = Some(Form {
            date: form_field(true, &date, cx),
            reference: form_field(false, "", cx),
            number: form_field(true, "", cx),
            description: form_field(false, "", cx),
            lines: Vec::new(),
            next_line: 0,
            facts,
            saved: None,
            failed: None,
            leaving: false,
            change: None,
        });
        self.add_line(cx);
        self.add_line(cx);
        if let Some(form) = &self.form {
            window.focus(&form.date.focus_handle(cx), cx);
        }
    }

    fn add_line(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.form.as_ref().map(|f| f.next_line) else {
            return;
        };
        let picker = cx.new(|cx| AccountPicker::new("בחירת חשבון", cx));
        cx.subscribe(&picker, move |this, _, &Picked(code), cx| {
            let lines = this.form.iter_mut().flat_map(|f| &mut f.lines);
            for line in lines.filter(|l| l.id == id) {
                line.account = code;
            }
            cx.notify();
        })
        .detach();
        let [debit, credit] = [Side::Debit, Side::Credit].map(|side| {
            let field = cx.new(|cx| Field::new(true, cx));
            cx.observe(&field, move |this, _, cx| this.typed(id, side, cx))
                .detach();
            field
        });
        if let Some(form) = &mut self.form {
            form.lines.push(LineFields {
                id,
                account: None,
                project: None,
                imported: Imported::default(),
                picker,
                debit,
                credit,
            });
            form.next_line += 1;
            form.offer_accounts(cx);
        }
        cx.notify();
    }

    /// An amount box changed: `=` asks for the difference, and a row has one side only.
    fn typed(&mut self, id: u64, side: Side, cx: &mut Context<Self>) {
        cx.notify();
        let Some(form) = &self.form else {
            return;
        };
        let Some(index) = form.lines.iter().position(|l| l.id == id) else {
            return;
        };
        let line = &form.lines[index];
        let (own, other) = match side {
            Side::Debit => (line.debit.clone(), line.credit.clone()),
            Side::Credit => (line.credit.clone(), line.debit.clone()),
        };
        let text = own.read(cx).text().to_owned();
        if text.contains('=') {
            let need = completion(&form.draft(cx).lines, index, side);
            let text = need.map_or_else(|| text.replace('=', ""), format_agorot);
            own.update(cx, |f, cx| f.set(&text, cx));
        } else if !text.is_empty() && !other.read(cx).text().is_empty() {
            other.update(cx, |f, cx| f.set("", cx));
        }
    }

    fn copy(&mut self, cell: Cell, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else {
            return;
        };
        let Some(copied) = copied(&form.draft(cx), form.facts.previous.as_ref(), cell) else {
            return;
        };
        match (copied, cell) {
            (Copied::Account(code), Cell::Account(i)) => {
                if let Some(line) = form.lines.get_mut(i) {
                    line.account = Some(code);
                }
                form.offer_accounts(cx);
            }
            (Copied::Text(text), cell) => {
                let field = match cell {
                    Cell::Date => Some(&form.date),
                    Cell::Reference => Some(&form.reference),
                    Cell::Description => Some(&form.description),
                    Cell::Debit(i) => form.lines.get(i).map(|l| &l.debit),
                    Cell::Credit(i) => form.lines.get(i).map(|l| &l.credit),
                    Cell::Account(_) => None,
                };
                if let Some(field) = field {
                    field.update(cx, |f, cx| f.set(&text, cx));
                }
            }
            (Copied::Account(_), _) => {}
        }
        cx.notify();
    }

    /// The keys of the screen that act before the focused control sees them. Escape is not one:
    /// an open list or menu takes it first, see `escape`.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let command = key.modifiers.secondary(cx);
        let plain = !key.modifiers.modified();
        match key.key.as_str() {
            "enter" if command && self.form.is_some() => self.submit(EntryStatus::Open, window, cx),
            "s" if command && self.form.is_some() => self.submit(EntryStatus::Draft, window, cx),
            "enter" if plain => {
                if !self.next_box(window, cx) {
                    return;
                }
            }
            "f11" if plain && (self.form.is_some() || self.filtering()) => {
                self.search_account(window, cx)
            }
            "f12" if plain && self.form.is_some() => {
                if let Some(cell) = self.cell(window, cx) {
                    self.copy(cell, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// The list is on the screen with its filters.
    fn filtering(&self) -> bool {
        let listed = self.loaded.as_ref().is_ok_and(|l| !l.empty);
        self.book.is_some() && self.shown.is_none() && listed
    }

    /// Back toward the list. A form with something in it asks for a second press.
    pub fn escape(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
            return;
        }
        if self.form.is_some() {
            self.cancel(cx);
        } else if self.shown.is_some() {
            self.leave_entry(cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    /// Saves the form. A correction of a final entry has no draft to save.
    fn submit(&mut self, status: EntryStatus, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        match &form.change {
            None => self.save(status, window, cx),
            Some(change) => {
                let allowed =
                    status == EntryStatus::Open || change.original.status == EntryStatus::Draft;
                if allowed && change.missing(cx).is_empty() {
                    self.save_change(cx);
                }
            }
        }
    }

    /// The boxes of the form in the order Enter walks them, and which of them F12 can fill.
    fn boxes(&self, cx: &gpui::App) -> Vec<(Option<Cell>, FocusHandle)> {
        let Some(form) = &self.form else {
            return Vec::new();
        };
        let field = |field: &Entity<Field>| field.focus_handle(cx);
        let mut boxes = Vec::new();
        if let Some(change) = &form.change {
            boxes.extend(change.fields().map(|f| (None, field(f))));
        }
        boxes.push((Some(Cell::Date), field(&form.date)));
        if form.change.is_none() {
            boxes.push((Some(Cell::Reference), field(&form.reference)));
            boxes.push((None, field(&form.number)));
        }
        boxes.push((Some(Cell::Description), field(&form.description)));
        for (i, line) in form.lines.iter().enumerate() {
            boxes.push((Some(Cell::Account(i)), line.picker.focus_handle(cx)));
            boxes.push((Some(Cell::Debit(i)), field(&line.debit)));
            boxes.push((Some(Cell::Credit(i)), field(&line.credit)));
        }
        boxes
    }

    /// Enter in a box of the form goes to the next one, and from the last one to a new row.
    /// False leaves the key to the control: a button, or an account box with nothing picked.
    fn next_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let boxes = self.boxes(cx);
        let Some(at) = boxes.iter().position(|(_, f)| f.is_focused(window)) else {
            return false;
        };
        if let (Some(Cell::Account(i)), Some(form)) = (boxes[at].0, &self.form)
            && form.lines.get(i).is_some_and(|l| l.account.is_none())
        {
            return false;
        }
        let next = match boxes.get(at + 1) {
            Some((_, next)) => next.clone(),
            None => {
                self.add_line(cx);
                let Some(line) = self.form.as_ref().and_then(|f| f.lines.last()) else {
                    return true;
                };
                line.picker.focus_handle(cx)
            }
        };
        window.focus(&next, cx);
        // A new row is not drawn yet.
        window.on_next_frame(kit::reveal_focus);
        true
    }

    /// The box F12 fills: the focused one, or else the first account still to be picked.
    fn cell(&self, window: &Window, cx: &gpui::App) -> Option<Cell> {
        let boxes = self.boxes(cx);
        if let Some((cell, _)) = boxes.iter().find(|(_, f)| f.is_focused(window)) {
            return *cell;
        }
        let lines = &self.form.as_ref()?.lines;
        let empty = lines.iter().position(|l| l.account.is_none());
        empty.map(Cell::Account)
    }

    /// F11: the account search of the row in focus, of the filter when there is no form.
    fn search_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = match &self.form {
            None => self.picker.clone(),
            Some(form) => {
                if form.lines.iter().any(|l| l.picker.read(cx).is_open()) {
                    return;
                }
                let row = match self.cell(window, cx) {
                    Some(Cell::Account(i) | Cell::Debit(i) | Cell::Credit(i)) => Some(i),
                    _ => form.lines.iter().position(|l| l.account.is_none()),
                };
                let line = row.and_then(|i| form.lines.get(i));
                let Some(line) = line.or_else(|| form.lines.last()) else {
                    return;
                };
                line.picker.clone()
            }
        };
        picker.update(cx, |picker, cx| picker.open(window, cx));
    }

    /// Records the form as a draft or as a final entry, then opens a fresh one on the same date.
    fn save(&mut self, status: EntryStatus, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        let book = self.open();
        let Some(form) = &mut self.form else {
            return;
        };
        let draft = form.draft(cx);
        let Ok(entry) = draft.check(&form.facts.taken, status) else {
            return;
        };
        let posted = book.and_then(|book| match book {
            Some(book) => book.post_entry(&entry).map(Some),
            None => Ok(None),
        });
        cx.notify();
        match posted {
            Ok(None) => {}
            Err(e) => form.failed = Some(e.to_string()),
            Ok(Some(_)) => {
                let what = match status {
                    EntryStatus::Draft => "נשמרה כטיוטה",
                    EntryStatus::Open => "נרשמה",
                };
                let saved = format!("פקודה {} {what}", reference(&entry));
                self.reveal(entry.date, cx);
                self.start_new(Some(draft.date), window, cx);
                if let Some(form) = &mut self.form {
                    form.saved = Some(saved);
                }
            }
        }
    }

    /// Changes the filters so that an entry of this date is listed.
    fn reveal(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        self.account = None;
        self.source = 0;
        self.status = 0;
        for field in [&self.text, &self.amount] {
            field.update(cx, |f, cx| f.set("", cx));
        }
        for (field, is_from) in [(&self.from, true), (&self.to, false)] {
            let outside = match parse_day(field.read(cx).text()) {
                Ok(Some(bound)) if is_from => date < bound,
                Ok(Some(bound)) => date > bound,
                Ok(None) => false,
                Err(_) => true,
            };
            if outside {
                field.update(cx, |f, cx| f.set(&day(date), cx));
            }
        }
        self.reload(cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        match &mut self.form {
            Some(form) if !form.leaving && form.dirty(cx) => form.leaving = true,
            _ => {
                self.form = None;
                self.reload(cx);
            }
        }
        cx.notify();
    }

    /// `AUDEN_DIALOG=new|new-filled|new-saved`: opens the form, types an entry into it and
    /// records it.
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(step, "new" | "new-filled" | "new-saved") {
            return;
        }
        self.start_new(None, window, cx);
        if step == "new" {
            return;
        }
        self.add_line(cx);
        let Some(form) = &mut self.form else {
            return;
        };
        form.reference.update(cx, |f, cx| f.set("9001", cx));
        form.description
            .update(cx, |f, cx| f.set("רכישת עץ אלון", cx));
        let samples = [
            (5000, "3559.32", ""),
            (1400, "640.68", ""),
            (1020, "", "4200.00"),
        ];
        for (line, (account, debit, credit)) in form.lines.iter_mut().zip(samples) {
            line.account = Some(account);
            line.debit.update(cx, |f, cx| f.set(debit, cx));
            line.credit.update(cx, |f, cx| f.set(credit, cx));
        }
        form.offer_accounts(cx);
        if step == "new-saved" {
            self.save(EntryStatus::Open, window, cx);
        }
    }

    /// Cancel, save as draft and post. The last two wait for a complete and balanced entry.
    fn form_actions(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        if form.change.is_some() {
            return self.change_actions(form, cx);
        }
        let ready = form
            .draft(cx)
            .check(&form.facts.taken, EntryStatus::Open)
            .is_ok();
        let (label, variant) = if form.leaving {
            ("יציאה בלי שמירה", Variant::DangerQuiet)
        } else {
            ("ביטול", Variant::Standard)
        };
        let cancel = kit::button("journal-cancel", t(label), variant)
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)));
        let save = |id: &'static str, label: &str, variant, status| {
            if !ready {
                return kit::disabled_button(id, t(label));
            }
            kit::button(id, t(label), variant)
                .on_click(cx.listener(move |this, _, window, cx| this.save(status, window, cx)))
        };
        let draft = save(
            "journal-draft",
            "שמירה כטיוטה",
            Variant::Standard,
            EntryStatus::Draft,
        );
        let post = save(
            "journal-post",
            "רישום סופי",
            Variant::Primary,
            EntryStatus::Open,
        );
        kit::row()
            .items_center()
            .gap(px(th::S_8))
            .child(cancel)
            .child(draft)
            .child(post)
    }

    /// The balance line, pinned under the form.
    pub fn footer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.form.as_ref()?;
        let draft = form.draft(cx);
        let (debit, credit) = sums(&draft.lines);
        let (message, balanced) = balance_message(&draft.lines);
        let mut missing = draft
            .check(&form.facts.taken, EntryStatus::Open)
            .err()
            .map(|p| p.missing)
            .unwrap_or_default();
        if let Some(change) = &form.change {
            missing.extend(change.missing(cx));
        }
        let missing = Some(missing)
            .filter(|m| !m.is_empty())
            .map(|m| kit::small(t(&format!("עוד חסר: {}", m.join(", ")))));
        let total = |label: &str, amount| {
            kit::para(t(&format!("{label} {}", ltr(ils(amount))))).text_color(th::ink())
        };
        let tone = if balanced { Tone::Ok } else { Tone::Warn };
        let line = kit::row()
            .items_center()
            .gap(px(th::S_24))
            .child(total("חובה", debit))
            .child(total("זכות", credit))
            .child(kit::status(t(&message), tone));
        let inner = div()
            .w_full()
            .max_w(px(th::PAGE_W))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(th::S_4))
            .child(line)
            .children(missing.map(|m| kit::row().child(m)));
        Some(
            div()
                .flex_none()
                .px(px(th::S_24))
                .py(px(th::S_12))
                .bg(th::surface())
                .border_t_1()
                .border_color(th::line())
                .child(inner),
        )
    }

    fn form_body(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let draft = form.draft(cx);
        let problems = draft
            .check(&form.facts.taken, EntryStatus::Open)
            .err()
            .unwrap_or_default();
        let saved = form
            .saved
            .as_ref()
            .filter(|_| !form.dirty(cx))
            .map(|saved| kit::saved(t(saved), None));
        let failed = form
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t("הפקודה לא נשמרה"), Some(t(e))));
        let leaving = form.leaving.then(|| {
            let title = t("הפקודה עוד לא נשמרה");
            let what = t("לחיצה נוספת על יציאה תמחק את מה שהוקלד");
            kit::banner(Tone::Warn, title, Some(what))
        });

        let error = |e: &Option<String>| {
            e.as_deref()
                .map(|e| kit::small(t(e)).text_color(th::danger()))
        };
        let input = |label: &str, width: f32, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(width)).child(field.clone()))
        };
        let number = kit::labelled("מספר", div().w(px(80.)).child(form.number.clone()));
        let free = (draft.number.is_empty() && !draft.reference.trim().is_empty()).then(|| {
            let free = next_free(&form.facts.taken, &draft.reference);
            kit::small(t(&format!("יירשם {}", ltr(free.to_string()))))
        });
        let fixed = |label: &str, text: String| {
            kit::labelled(
                label,
                div().child(kit::para(t(&text)).text_color(th::ink())),
            )
        };
        let (reference_box, number_box) = match &form.change {
            Some(change) => (
                fixed("אסמכתא", change.original.reference.clone()),
                fixed("מספר", ltr(change.original.number.to_string())),
            ),
            None => (
                input("אסמכתא", 140., &form.reference),
                number.children(free),
            ),
        };
        let header = kit::filter_bar()
            .child(input("תאריך", 130., &form.date).children(error(&problems.date)))
            .child(reference_box)
            .child(number_box)
            .child(input("תיאור", 300., &form.description));
        let number_error = error(&problems.number);

        let heading = line_row(
            kit::small(t("חשבון")),
            kit::figure(kit::small(t("חובה ₪"))),
            kit::figure(kit::small(t("זכות ₪"))),
            div(),
        );
        let mut lines = kit::card().gap(px(th::S_8)).child(heading);
        for (index, line) in form.lines.iter().enumerate() {
            let id = line.id;
            let remove = kit::button(
                ("journal-line-remove", id),
                t("הסרה"),
                Variant::SubtleDanger,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = &mut this.form {
                    form.lines.retain(|l| l.id != id);
                }
                cx.notify();
            }));
            let row = line_row(
                line.picker.clone(),
                line.debit.clone(),
                line.credit.clone(),
                remove,
            );
            let wrong = problems.lines.get(index).and_then(error);
            lines = lines.child(kit::col().gap(px(th::S_4)).child(row).children(wrong));
        }
        let add = kit::button("journal-line-add", t("הוספת שורה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.add_line(cx)));
        let none = form
            .facts
            .accounts
            .is_empty()
            .then(|| kit::fill(kit::small(t("אין בספר חשבונות"))).text_color(th::danger()));
        let keys = "Enter לשדה הבא, Ctrl+Enter שמירה, Ctrl+S טיוטה, Esc חזרה, F11 חיפוש חשבון, F12 העתקה מהשורה או מהפקודה הקודמת, = השלמה לאיזון";
        let lines = lines
            .children(none)
            .child(kit::note(t(keys)))
            .child(kit::row().child(add));

        let today = chrono::Local::now().date_naive();
        let warned = warnings(&draft, &form.facts, today);
        let warned = (!warned.is_empty()).then(|| {
            let body = warned.join(" · ");
            kit::banner(Tone::Warn, t("כדאי לבדוק, אפשר לשמור"), Some(t(&body)))
        });

        let change = form.change.as_ref().map(|change| change.panel());
        kit::groups()
            .children(change)
            .children(saved)
            .children(failed)
            .children(leaving)
            .child(kit::card().child(header).children(number_error))
            .child(lines)
            .children(warned)
    }
}

/// The columns shared by the rows and their headings.
fn line_row(
    account: impl IntoElement,
    debit: impl IntoElement,
    credit: impl IntoElement,
    end: impl IntoElement,
) -> Div {
    kit::columns()
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(kit::row().child(account)),
        )
        .child(div().w(px(140.)).flex_none().child(debit))
        .child(div().w(px(140.)).flex_none().child(credit))
        .child(kit::row().w(px(64.)).flex_none().child(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_journal_filters_and_links_to_its_documents() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let number = source.book.unwrap().parse().unwrap();
        let book = BusinessDb::open(&source.db)
            .unwrap()
            .open_book(&number)
            .unwrap();
        let by = |filter: JournalFilter, status| find(&book, &Wanted { filter, status }).unwrap();

        let all = by(JournalFilter::default(), None);
        assert_eq!(all.len(), 4);
        assert!(all.windows(2).all(|w| w[0].entry.date >= w[1].entry.date));
        assert_eq!(
            by(JournalFilter::default(), Some(EntryStatus::Draft)).len(),
            1
        );
        let manual = JournalFilter {
            source: Some(SourceKind::Manual),
            ..Default::default()
        };
        assert_eq!(by(manual, None).len(), 3);
        let amount = JournalFilter {
            amount: Some(314_250),
            ..Default::default()
        };
        let multi = by(amount, None);
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].entry.lines.len(), 4);
        let text = JournalFilter {
            text: Some("חשמל".to_owned()),
            account: Some(1020),
            ..Default::default()
        };
        assert_eq!(by(text, None).len(), 1);

        let invoice = JournalFilter {
            source: Some(SourceKind::Document),
            ..Default::default()
        };
        let detail = book.entry_detail(by(invoice, None)[0].id).unwrap();
        assert!(matches!(
            source_link(&book, &detail).unwrap(),
            Some(Event::Document(_))
        ));
        let own = book.entry_detail(multi[0].id).unwrap();
        assert_eq!(source_link(&book, &own).unwrap(), None);
    }

    fn row(account: u32, debit: &str, credit: &str) -> LineText {
        LineText {
            account: Some(account),
            project: None,
            imported: Imported::default(),
            debit: debit.to_owned(),
            credit: credit.to_owned(),
        }
    }

    fn typed(lines: Vec<LineText>) -> Draft {
        Draft {
            date: "28/12/2026".to_owned(),
            reference: "77".to_owned(),
            number: String::new(),
            description: "שכר דירה".to_owned(),
            lines,
        }
    }

    #[test]
    fn the_balance_line_says_which_side_is_short_and_by_how_much() {
        let mut lines = vec![row(5000, "3559.32", ""), row(1400, "640.68", "")];
        let short = format!("חסר בזכות {}", ltr(ils(420_000)));
        assert_eq!(balance_message(&lines), (short, false));
        lines.push(row(1020, "", "5000"));
        let short = format!("חסר בחובה {}", ltr(ils(80_000)));
        assert_eq!(balance_message(&lines), (short, false));
        lines[2].credit = "4200".to_owned();
        assert!(balance_message(&lines).1);
        assert!(!balance_message(&[LineText::default()]).1);
    }

    #[test]
    fn the_difference_completes_the_row_on_the_side_that_is_short() {
        let lines = [
            row(5000, "3559.32", ""),
            row(1400, "640.68", ""),
            // What the row holds now does not count.
            row(1020, "", "1"),
        ];
        assert_eq!(completion(&lines, 2, Side::Credit), Some(420_000));
        assert_eq!(completion(&lines, 2, Side::Debit), None);
    }

    #[test]
    fn a_form_that_cannot_be_saved_says_why() {
        let taken = [("77".to_owned(), 4)];
        let mut draft = typed(vec![row(5000, "10", ""), LineText::default()]);
        draft.number = "4".to_owned();
        let problems = draft.check(&taken, EntryStatus::Open).unwrap_err();
        assert!(problems.number.unwrap().contains(&ltr("5")));
        assert_eq!(problems.missing, ["לפחות שתי שורות"]);
        draft.lines = vec![row(5000, "10", "10"), row(1020, "", "abc")];
        let problems = draft.check(&taken, EntryStatus::Open).unwrap_err();
        assert!(problems.lines.iter().all(Option::is_some));
    }

    #[test]
    fn f12_copies_from_the_row_above_or_from_the_previous_entry() {
        let draft = typed(vec![row(5000, "12.50", ""), LineText::default()]);
        let previous = draft_entry();
        let from = |cell| copied(&draft, Some(&previous), cell);
        assert_eq!(from(Cell::Account(1)), Some(Copied::Account(5000)));
        assert_eq!(from(Cell::Debit(1)), Some(Copied::Text("12.50".to_owned())));
        assert_eq!(from(Cell::Credit(1)), None);
        assert_eq!(from(Cell::Account(0)), Some(Copied::Account(1020)));
        assert_eq!(from(Cell::Reference), Some(Copied::Text("12".to_owned())));
    }

    fn draft_entry() -> JournalEntry {
        let mut draft = typed(vec![row(1020, "5", ""), row(1000, "", "5")]);
        draft.reference = "12".to_owned();
        draft.check(&[], EntryStatus::Open).unwrap()
    }

    #[test]
    fn a_saved_entry_shows_in_the_list_and_takes_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        let number = source.book.unwrap().parse().unwrap();
        let book = BusinessDb::open(&source.db)
            .unwrap()
            .open_book(&number)
            .unwrap();
        let draft = typed(vec![
            row(5000, "3559.32", ""),
            row(1400, "640.68", ""),
            row(1020, "", "4200"),
            LineText::default(),
        ]);
        let facts = read_facts(&book).unwrap();
        let entry = draft.check(&facts.taken, EntryStatus::Draft).unwrap();
        book.post_entry(&entry).unwrap();

        let listed = find(&book, &Wanted::default()).unwrap();
        assert!(listed.iter().any(|f| f.entry.reference == "77"
            && f.entry.status == EntryStatus::Draft
            && total(&f.entry.lines, Side::Credit) == 420_000));
        let facts = read_facts(&book).unwrap();
        assert_eq!(next_free(&facts.taken, "77"), 2);
        assert_eq!(facts.previous.as_ref().unwrap().reference, "77");
        let later = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        assert!(
            warnings(&draft, &facts, later)
                .iter()
                .any(|w| w == "התאריך עתידי")
        );
    }
}
