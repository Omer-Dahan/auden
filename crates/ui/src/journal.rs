//! The journal of the open book (פקודות יומן): filter the entries, look at one with its debit
//! and credit sides, and follow it to the document it came from.

use std::collections::HashMap;
use std::path::PathBuf;

use auden_core::account::Side;
use auden_core::document::DocumentKind;
use auden_core::expense;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::money::parse_agorot;
use auden_store::{
    BookDb, BusinessDb, EntryDetail, EntryLock, FoundEntry, JournalFilter, SourceKind, StoreError,
};
use chrono::{Datelike, NaiveDate};
use gpui::{AnyElement, Context, Div, Entity, EventEmitter, Window, div, prelude::*, px};

use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::theme as th;

/// The most rows the list draws.
const SHOWN: usize = 200;

/// Where the source of an entry can be looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Document(i64),
    Receipts,
    Expenses,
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
        };
        let Some(book) = self.open()? else {
            return Ok(loaded);
        };
        for account in book.list_accounts()? {
            loaded.names.insert(account.code, account.name.clone());
            loaded.accounts.push((account.code, account.name));
        }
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
        let accounts = self.loaded.as_ref().map(|l| l.accounts.clone());
        let (accounts, account) = (accounts.unwrap_or_default(), self.account);
        self.picker
            .update(cx, |picker, cx| picker.show(accounts, account, cx));
    }

    /// Back to the list, read again.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.reload(cx);
        cx.notify();
    }

    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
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
        match self.shown {
            Some(_) => "journal-entry",
            None => "journal",
        }
    }

    /// The button beside the page title.
    pub fn actions(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.shown.as_ref()?;
        let back = kit::button("journal-back", t("חזרה לרשימה"), Variant::Standard)
            .on_click(cx.listener(|this, _, _, cx| this.visit(cx)));
        Some(back.into_any_element())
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
        match &self.shown {
            Some(Ok(shown)) => detail(loaded, shown, cx),
            Some(Err(error)) => failed(error),
            None if loaded.empty => kit::empty_state(Icon::Book, t("עדיין אין פקודות יומן"), None),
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
        let picker = self.picker.clone();
        let keys = div().w_full().on_key_down(move |event, window, cx| {
            if event.keystroke.key == "f11" {
                picker.update(cx, |picker, cx| picker.open(window, cx));
                cx.stop_propagation();
            }
        });
        keys.child(kit::card().child(first).child(second))
    }

    fn list(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let filters = self.filters(cx);
        let found = if loaded.found.is_empty() {
            let clear = kit::clear_filter("journal-clear")
                .on_click(cx.listener(|this, _, _, cx| this.clear(cx)));
            kit::no_results(t("אין פקודות שמתאימות לסינון"), clear)
        } else {
            let rows = loaded.found.iter().take(SHOWN);
            let rows = rows.map(|f| self.row(loaded, f, cx)).collect();
            let mut headers = ["תאריך", "אסמכתא", "תיאור", "חובה", "זכות", "סכום"]
                .map(t)
                .to_vec();
            headers.push("".into());
            kit::table(headers, &[1.1, 1.2, 1.7, 1.4, 1.4, 1.2, 0.8], &[0, 5], rows)
        };
        let count = loaded.found.len();
        let more = (count > SHOWN).then(|| {
            kit::small(t(&format!(
                "מוצגות {} הפקודות האחרונות מתוך {}. צמצום הסינון יציג את השאר.",
                ltr(SHOWN.to_string()),
                ltr(count.to_string())
            )))
        });
        kit::groups().child(filters).child(found).children(more)
    }

    fn row(&self, loaded: &Loaded, found: &FoundEntry, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let description = kit::col().child(t(&entry.description)).children(
            (entry.status == EntryStatus::Draft)
                .then(|| kit::status(t(status_label(entry.status)), Tone::Warn)),
        );
        let view = kit::button(("journal-view", id as u64), t("צפייה"), Variant::Subtle)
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
            view.into_any_element(),
        ]
    }
}

fn status_label(status: EntryStatus) -> &'static str {
    match status {
        EntryStatus::Draft => "טיוטה",
        EntryStatus::Open => "סופית",
    }
}

fn reference(entry: &JournalEntry) -> String {
    format!("{} ({})", entry.reference, ltr(entry.number.to_string()))
}

/// One entry: what it is and where it came from, then debit beside credit.
fn detail(loaded: &Loaded, shown: &Shown, cx: &mut Context<Journal>) -> Div {
    let entry = &shown.detail.entry;
    let value = |label: &str, value: gpui::SharedString| {
        kit::setting(t(label)).end(kit::para(value).text_color(th::ink()))
    };
    let source = &shown.detail.source;
    let mut origin = kit::setting(t("מקור"));
    origin = origin.sub(t(source.name.as_deref().unwrap_or("פקודה שנרשמה ידנית")));
    let origin = match shown.link {
        Some(event) => {
            let label = match event {
                Event::Document(_) => "מעבר למסמך",
                Event::Receipts => "מעבר לקבלות",
                Event::Expenses => "מעבר לחשבוניות הוצאה",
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
        if matches!(lock, EntryLock::BankMatched(_) | EntryLock::ClosedYear) {
            header.push(value("נעילה", t(&lock.message())));
        }
    }

    let column = |side: Side| {
        let mut rows = Vec::new();
        for line in entry.lines.iter().filter(|l| l.side == side) {
            let project = line
                .project
                .map(|code| t(&format!("פרויקט {}", ltr(code.to_string()))));
            rows.push(
                kit::setting(t(&loaded.account(line.account)))
                    .sub(project)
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

    kit::groups().child(kit::stack(header)).child(sides)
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
}
