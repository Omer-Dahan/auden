//! The deposits page (הפקדות וצ'קים): what waits to be taken to the bank, the cheques by due
//! date, and the deposits of a period. A book that lacks the accounts a deposit posts to is asked
//! for them here.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use auden_core::account::{Account, AccountType, Side};
use auden_core::cheque::{ChequeDirection, ChequeState};
use auden_core::deposit::DepositKind;
use auden_store::{
    BankAccount, BankAccountCard, BookDb, ChequeKey, ChequeRow, Deposit, PaymentAccounts,
    ReceiptLineRef, StoreError,
};
use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, SharedString, Window,
    div, prelude::*, px,
};

use crate::bank::account_label;
use crate::doc_new::{self, FormKey};
use crate::documents::{day, ils, parse_day};
use crate::field::{AccountPicker, Field, Picked};
use crate::journal;
use crate::kit::{self, Icon, Tone, Variant, ltr, t};
use crate::reports::open_book;
use crate::theme as th;

const KEYS: &str = "רווח לסימון שורה, חצים בין השורות, Ctrl+Enter לרישום ההפקדה, Esc לניקוי הסימון";

const KINDS: [DepositKind; 2] = [DepositKind::Cheque, DepositKind::Cash];

/// The accounts a deposit needs, in the order of the setup form, with the name and the code a new
/// one gets.
const ROLES: [(&str, &str, u32); 3] = [
    ("חשבון קופה", "קופה", 1010),
    ("חשבון צ'קים", "צ'קים לפרעון", 1030),
    ("חשבון בנק בהנהלת החשבונות", "בנק", 1020),
];
const CASH: usize = 0;
const CHEQUE: usize = 1;
const BANK: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    New,
    Cheques,
    Report,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::New, Tab::Cheques, Tab::Report];

    fn name(self) -> &'static str {
        match self {
            Tab::New => "להפקדה",
            Tab::Cheques => "צ'קים",
            Tab::Report => "דוח הפקדות",
        }
    }
}

/// A receipt line that may go into a deposit.
#[derive(Clone)]
struct Item {
    id: i64,
    source: ReceiptLineRef,
    /// The due date of a cheque, the receipt date of cash.
    date: NaiveDate,
    party: String,
    /// The number, bank and branch of a cheque.
    cheque: Option<(u64, u32, u32)>,
    amount: i64,
}

struct Loaded {
    /// The active bank accounts.
    banks: Vec<BankAccountCard>,
    payments: PaymentAccounts,
    accounts: Vec<(u32, String)>,
    cheques: Vec<ChequeRow>,
    cash: Vec<Item>,
}

impl Loaded {
    fn ready(&self) -> bool {
        self.payments.cash.is_some() && self.payments.cheque.is_some() && !self.banks.is_empty()
    }
}

/// The question before a deposit is cancelled.
struct Cancel {
    kind: DepositKind,
    number: u32,
    matched: bool,
    date: Entity<Field>,
    reason: Entity<Field>,
    failed: Option<String>,
}

pub struct Deposits {
    db: PathBuf,
    book: Option<String>,
    tab: Tab,
    data: Option<Result<Loaded, String>>,
    /// Places in `KINDS` and in the bank accounts.
    kind: usize,
    bank: usize,
    date: Entity<Field>,
    /// Whether cheques that fall due after the deposit date are listed.
    deferred: bool,
    marked: HashSet<i64>,
    checks: HashMap<i64, FocusHandle>,
    /// The focus goes to the first box, once it is drawn.
    landing: bool,
    every_cheque: bool,
    from: Entity<Field>,
    to: Entity<Field>,
    listed: Result<Vec<Deposit>, String>,
    /// The dates the data was read for, as typed.
    shown: [String; 3],
    pickers: [Entity<AccountPicker>; 3],
    chosen: [Option<u32>; 3],
    /// Bank, branch and account number of a new bank account.
    numbers: [Entity<Field>; 3],
    cancel: Option<Cancel>,
    dialog_focus: FocusHandle,
    failed: Option<String>,
    done: Option<String>,
}

fn key(source: ReceiptLineRef) -> i64 {
    i64::from(source.receipt) << 32 | i64::from(source.line)
}

fn read(book: &BookDb) -> Result<Loaded, StoreError> {
    let mut banks = book.list_bank_accounts()?;
    banks.retain(|card| card.active);
    let cash = book
        .cash_to_deposit()?
        .into_iter()
        .map(|line| Item {
            id: key(line.source),
            source: line.source,
            date: line.received,
            party: line.customer,
            cheque: None,
            amount: line.amount,
        })
        .collect();
    Ok(Loaded {
        banks,
        payments: book.payment_accounts()?,
        accounts: book
            .list_accounts()?
            .into_iter()
            .map(|a| (a.code, a.name))
            .collect(),
        cheques: book.cheques()?,
        cash,
    })
}

/// The received cheques still in the till.
fn waiting_cheques(rows: &[ChequeRow]) -> impl Iterator<Item = Item> {
    rows.iter().filter_map(|row| {
        let ChequeKey::Received { receipt, line } = row.key else {
            return None;
        };
        let cheque = &row.cheque;
        let source = ReceiptLineRef { receipt, line };
        (row.state == ChequeState::Open).then(|| Item {
            id: key(source),
            source,
            date: cheque.due,
            party: cheque.party.clone(),
            cheque: Some((cheque.number, cheque.bank, cheque.branch)),
            amount: cheque.amount,
        })
    })
}

/// The number of a cheque with its bank and branch, as one left-to-right run.
fn cheque_name(number: u64, bank: u32, branch: u32) -> String {
    ltr(format!("{number} ({bank}-{branch})"))
}

fn state_name(row: &ChequeRow) -> (&'static str, Tone) {
    match row.state {
        ChequeState::Open => ("פתוח", Tone::Neutral),
        ChequeState::Deposited => ("הופקד", Tone::Ok),
        ChequeState::Paid => ("נפרע", Tone::Ok),
        ChequeState::Bounced => ("חזר", Tone::Bad),
        ChequeState::Cancelled => ("בוטל", Tone::Warn),
    }
}

impl Deposits {
    pub fn new(db: PathBuf, book: Option<String>, cx: &mut Context<Self>) -> Self {
        let dates: [Entity<Field>; 3] = std::array::from_fn(|_| {
            let field = cx.new(|cx| Field::new(true, cx));
            cx.observe(&field, |this: &mut Self, _, cx| {
                if this.typed(cx) != this.shown {
                    this.done = None;
                    this.failed = None;
                    this.reload(cx);
                }
            })
            .detach();
            field
        });
        let [date, from, to] = dates;
        let pickers: [Entity<AccountPicker>; 3] = std::array::from_fn(|role| {
            let picker = cx.new(|cx| AccountPicker::new("חשבון חדש", cx));
            cx.subscribe(&picker, move |this: &mut Self, _, &Picked(code), cx| {
                this.chosen[role] = code;
                this.reload(cx);
            })
            .detach();
            picker
        });
        let numbers = std::array::from_fn(|_| cx.new(|cx| Field::new(true, cx)));
        let mut this = Deposits {
            db,
            book: None,
            tab: Tab::New,
            data: None,
            kind: 0,
            bank: 0,
            date,
            deferred: false,
            marked: HashSet::new(),
            checks: HashMap::new(),
            landing: false,
            every_cheque: false,
            from,
            to,
            listed: Ok(Vec::new()),
            shown: Default::default(),
            pickers,
            chosen: [None; 3],
            numbers,
            cancel: None,
            dialog_focus: cx.focus_handle(),
            failed: None,
            done: None,
        };
        this.open_book(book, cx);
        this
    }

    /// Another business: nothing marked, today's deposit and the year so far.
    pub fn open_book(&mut self, book: Option<String>, cx: &mut Context<Self>) {
        self.book = book;
        self.tab = Tab::New;
        self.kind = 0;
        self.bank = 0;
        self.deferred = false;
        self.every_cheque = false;
        self.marked.clear();
        self.chosen = [None; 3];
        for field in &self.numbers {
            field.update(cx, |f, cx| f.set("", cx));
        }
        let today = chrono::Local::now().date_naive();
        let new_year = today.with_ordinal(1).unwrap_or(today);
        self.date.update(cx, |f, cx| f.set(&day(today), cx));
        self.from.update(cx, |f, cx| f.set(&day(new_year), cx));
        self.to.update(cx, |f, cx| f.set(&day(today), cx));
        self.visit(cx);
    }

    /// The book may have changed since the last visit.
    pub fn visit(&mut self, cx: &mut Context<Self>) {
        self.cancel = None;
        self.failed = None;
        self.done = None;
        self.reload(cx);
    }

    /// Arrive on `tab` from elsewhere: the deposit form starts on its first line.
    pub fn enter(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.show_tab(tab, cx);
        self.landing = tab == Tab::New;
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.failed = None;
        self.done = None;
        cx.notify();
    }

    fn open(&self) -> Result<BookDb, String> {
        let book = self.book.as_deref().ok_or_else(String::new)?;
        open_book(&self.db, book).map_err(|e| e.to_string())
    }

    fn typed(&self, cx: &gpui::App) -> [String; 3] {
        [&self.date, &self.from, &self.to].map(|f| f.read(cx).text().to_owned())
    }

    fn day_of(&self, field: usize) -> Result<NaiveDate, String> {
        parse_day(&self.shown[field])?.ok_or_else(|| "יש למלא את התאריך".to_owned())
    }

    /// The lines on offer, as the kind, the deposit date and the switch leave them.
    fn offered<'a>(&self, data: &'a Loaded) -> Vec<std::borrow::Cow<'a, Item>> {
        use std::borrow::Cow;
        if KINDS[self.kind] == DepositKind::Cash {
            return data.cash.iter().map(Cow::Borrowed).collect();
        }
        let until = self.day_of(0).ok().filter(|_| !self.deferred);
        waiting_cheques(&data.cheques)
            .filter(|item| until.is_none_or(|date| item.date <= date))
            .map(Cow::Owned)
            .collect()
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.shown = self.typed(cx);
        let book = self.open();
        self.data = self.book.is_some().then(|| {
            let book = book.as_ref().map_err(Clone::clone)?;
            read(book).map_err(|e| e.to_string())
        });
        self.listed = book.and_then(|book| {
            let (from, to) = (self.day_of(1)?, self.day_of(2)?);
            book.list_deposits(from, to).map_err(|e| e.to_string())
        });
        let ids: Vec<i64> = match &self.data {
            Some(Ok(data)) => self.offered(data).iter().map(|item| item.id).collect(),
            _ => Vec::new(),
        };
        self.marked.retain(|id| ids.contains(id));
        self.checks.retain(|id, _| ids.contains(id));
        for id in ids {
            self.checks
                .entry(id)
                .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true));
        }
        if let Some(Ok(data)) = &self.data {
            self.bank = self.bank.min(data.banks.len().saturating_sub(1));
            let set = [data.payments.cash, data.payments.cheque, data.payments.bank];
            for (role, picker) in self.pickers.iter().enumerate() {
                let (accounts, chosen) = (data.accounts.clone(), self.chosen[role].or(set[role]));
                picker.update(cx, |picker, cx| picker.show(accounts, chosen, cx));
            }
        }
        cx.notify();
    }

    /// The first box of the form, once after it was entered or a deposit was stored.
    pub fn take_land(&mut self) -> Option<FocusHandle> {
        if !std::mem::take(&mut self.landing) || self.tab != Tab::New {
            return None;
        }
        let Some(Ok(data)) = &self.data else {
            return None;
        };
        if !data.ready() {
            return None;
        }
        let first = self.offered(data).first()?.id;
        self.checks.get(&first).cloned()
    }

    fn toggle(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.marked.remove(&id) {
            self.marked.insert(id);
        }
        self.failed = None;
        self.done = None;
        cx.notify();
    }

    /// Stores the marked lines as one deposit, with its journal entry.
    fn save(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let lines: Vec<ReceiptLineRef> = self
            .offered(data)
            .iter()
            .filter(|item| self.marked.contains(&item.id))
            .map(|item| item.source)
            .collect();
        let Some(bank) = data.banks.get(self.bank).map(|card| card.account) else {
            return;
        };
        let kind = KINDS[self.kind];
        let saved = if lines.is_empty() {
            Err("יש לסמן לפחות שורה אחת".to_owned())
        } else {
            self.day_of(0).and_then(|date| {
                let book = self.open()?;
                book.add_deposit(kind, date, bank, &lines)
                    .map_err(|e| e.to_string())
            })
        };
        match saved {
            Ok(deposit) => {
                self.marked.clear();
                self.failed = None;
                self.done = Some(format!(
                    "הפקדת {} {} נרשמה, {}",
                    kind.label(),
                    ltr(deposit.number.to_string()),
                    ltr(ils(deposit.total))
                ));
                self.landing = true;
                self.reload(cx);
            }
            Err(e) => {
                self.failed = Some(e);
                self.done = None;
                cx.notify();
            }
        }
    }

    /// Creates the accounts the form left to be created, and records the settings.
    fn save_setup(&mut self, cx: &mut Context<Self>) {
        kit::close_menu();
        self.failed = self.set_up(cx).err();
        if self.failed.is_none() {
            self.chosen = [None; 3];
            self.landing = true;
        }
        self.reload(cx);
    }

    fn set_up(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let text = |e: StoreError| e.to_string();
        let Some(Ok(data)) = &self.data else {
            return Ok(());
        };
        let payments = data.payments;
        let new_bank = data.banks.is_empty();
        let number = |field: &Entity<Field>| field.read(cx).text().trim().parse::<u32>().ok();
        let bank = if new_bank {
            let [Some(bank), Some(branch), Some(number)] = self.numbers.each_ref().map(number)
            else {
                return Err("יש למלא מספר בנק, סניף ומספר חשבון בספרות".to_owned());
            };
            Some(BankAccount {
                bank,
                branch,
                number,
            })
        } else {
            None
        };
        let mut codes = [payments.cash, payments.cheque, payments.bank];
        let needed = [payments.cash.is_none(), payments.cheque.is_none(), new_bank];
        for role in [CASH, CHEQUE, BANK] {
            if needed[role] {
                codes[role] = self.chosen[role].or(codes[role]);
            }
        }
        let picked: Vec<u32> = codes.iter().flatten().copied().collect();
        if (1..picked.len()).any(|i| picked[..i].contains(&picked[i])) {
            return Err("לכל תפקיד צריך חשבון נפרד".to_owned());
        }
        let book = self.open()?;
        let mut taken: Vec<u32> = data.accounts.iter().map(|a| a.0).collect();
        for role in [CASH, CHEQUE, BANK] {
            if !needed[role] || codes[role].is_some() {
                continue;
            }
            let (_, name, from) = ROLES[role];
            let code = (from..)
                .find(|code| !taken.contains(code))
                .ok_or_else(|| "אין מספר חשבון פנוי".to_owned())?;
            book.add_account(&Account {
                code,
                name: name.to_owned(),
                side: Side::Debit,
                kind: AccountType::Asset,
                sort_code: None,
                vat_code: None,
                report_section: "1".to_owned(),
            })
            .map_err(text)?;
            taken.push(code);
            codes[role] = Some(code);
            // Chosen from now on, so that a later failure does not create it twice.
            self.chosen[role] = Some(code);
        }
        let [cash, cheque, ledger] = codes;
        book.save_payment_accounts(&PaymentAccounts {
            cash,
            cheque,
            bank: ledger,
            card: payments.card,
        })
        .map_err(text)?;
        if let (Some(account), Some(ledger)) = (bank, ledger) {
            book.open_bank_account(account, ledger, "").map_err(text)?;
        }
        Ok(())
    }

    /// Back to the form with the lines of a cancelled deposit marked.
    pub(crate) fn redeposit(&mut self, kind: DepositKind, number: u32, cx: &mut Context<Self>) {
        let Ok(Some(old)) = self.listed.as_ref().map(|list| {
            list.iter()
                .find(|d| d.kind == kind && d.number == number)
                .cloned()
        }) else {
            return;
        };
        self.show_tab(Tab::New, cx);
        self.kind = KINDS.iter().position(|&k| k == kind).unwrap_or(0);
        if let Some(Ok(data)) = &self.data {
            let at = data
                .banks
                .iter()
                .position(|b| b.account == old.bank_account);
            self.bank = at.unwrap_or(0);
        }
        // A deferred cheque that was deposited before is listed again.
        self.deferred = true;
        self.reload(cx);
        let lines = old.lines.iter().map(|line| key(line.source));
        self.marked = lines.filter(|id| self.checks.contains_key(id)).collect();
        if self.marked.len() < old.lines.len() {
            self.failed = Some("חלק מהשורות של ההפקדה כבר אינן זמינות להפקדה".to_owned());
        }
        self.landing = true;
        cx.notify();
    }

    pub(crate) fn ask(
        &mut self,
        kind: DepositKind,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        kit::close_menu();
        let matched = self
            .open()
            .and_then(|book| {
                book.deposit_matched(kind, number)
                    .map_err(|e| e.to_string())
            })
            .unwrap_or_default();
        let date = cx.new(|cx| Field::new(true, cx));
        let today = chrono::Local::now().date_naive();
        date.update(cx, |f, cx| f.set(&day(today), cx));
        let reason = cx.new(|cx| Field::new(false, cx));
        let focus = reason.focus_handle(cx);
        self.cancel = Some(Cancel {
            kind,
            number,
            matched,
            date,
            reason,
            failed: None,
        });
        self.done = None;
        cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = &self.cancel else {
            return;
        };
        let (kind, number) = (ask.kind, ask.number);
        let reason = ask.reason.read(cx).text().to_owned();
        let cancelled = parse_day(ask.date.read(cx).text())
            .and_then(|date| date.ok_or_else(|| "יש למלא את התאריך".to_owned()))
            .and_then(|date| {
                let book = self.open()?;
                book.cancel_deposit(kind, number, date, &journal::user(), &reason)
                    .map_err(|e| e.to_string())
            });
        match cancelled {
            Ok(()) => {
                self.cancel = None;
                self.done = Some(format!(
                    "הפקדת {} {} בוטלה",
                    kind.label(),
                    ltr(number.to_string())
                ));
                self.reload(cx);
            }
            Err(e) => {
                if let Some(ask) = &mut self.cancel {
                    ask.failed = Some(e);
                }
                cx.notify();
            }
        }
    }

    /// Up and Down walk the boxes of the lines.
    fn arrow(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Ok(data)) = &self.data else {
            return false;
        };
        let boxes: Vec<&FocusHandle> = self
            .offered(data)
            .iter()
            .filter_map(|item| self.checks.get(&item.id))
            .collect();
        let Some(at) = boxes.iter().position(|f| f.is_focused(window)) else {
            return false;
        };
        let to = match key {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(boxes.len() - 1),
            "home" => 0,
            "end" => boxes.len() - 1,
            _ => return false,
        };
        doc_new::focus_on(boxes[to], window, cx);
        true
    }

    /// Ctrl+Enter records the deposit, or the accounts when they are asked for.
    pub fn screen_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != Tab::New {
            return;
        }
        let ready = matches!(&self.data, Some(Ok(data)) if data.ready());
        let taken = match doc_new::form_key(event, cx) {
            Some(FormKey::Save) => {
                if ready {
                    self.save(cx);
                } else {
                    self.save_setup(cx);
                }
                true
            }
            Some(FormKey::Next) if !ready => {
                let boxes = self.numbers.each_ref().map(|f| f.focus_handle(cx));
                doc_new::walk_boxes(&boxes, window, cx)
            }
            _ => {
                let key = &event.keystroke;
                !key.modifiers.modified() && self.arrow(&key.key, window, cx)
            }
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub fn escape(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if doc_new::is_escape(event) && self.tab == Tab::New && !self.marked.is_empty() {
            self.marked.clear();
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// `AUDEN_DIALOG=setup|new|new-marked|new-saved|cheques|list|cancel` with `AUDEN_DEMO=1`: the
    /// accounts form, cheques that wait, two of them marked, a stored deposit, the cheques, the
    /// deposits of the year, and the question that cancels one.
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let demo = std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1");
        let known = [
            "new",
            "new-marked",
            "new-saved",
            "cheques",
            "list",
            "cancel",
        ];
        if !demo || !known.contains(&step) {
            return;
        }
        let Ok(book) = self.open() else {
            return;
        };
        if let Err(error) = sample(&book, chrono::Local::now().date_naive()) {
            eprintln!("the deposit sample was not made: {error}");
        }
        self.reload(cx);
        let tab = match step {
            "cheques" => Tab::Cheques,
            "list" | "cancel" => Tab::Report,
            _ => Tab::New,
        };
        self.enter(tab, cx);
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let first_two: Vec<i64> = self.offered(data).iter().take(2).map(|i| i.id).collect();
        match step {
            "new-marked" => self.marked = first_two.into_iter().collect(),
            "new-saved" | "list" | "cancel" => {
                self.marked = first_two.into_iter().collect();
                self.save(cx);
                if step == "cancel" {
                    self.ask(DepositKind::Cheque, 1, window, cx);
                }
                if step != "new-saved" {
                    self.done = None;
                }
            }
            _ => {}
        }
    }

    pub fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if self.book.is_none() {
            return div().child(kit::no_business(
                Icon::Book,
                "ההפקדות נפתחות אחרי בחירת עסק",
            ));
        }
        let view = cx.entity();
        let tab = Tab::ALL.iter().position(|&x| x == self.tab).unwrap_or(0);
        let tabs = kit::tabs(
            "deposit-tabs",
            Tab::ALL.map(|x| t(x.name())).to_vec(),
            tab,
            move |i, _, cx| view.update(cx, |this, cx| this.show_tab(Tab::ALL[i], cx)),
        );
        let done = self.done.as_ref().map(|text| kit::saved(t(text), None));
        let failed = self
            .failed
            .as_ref()
            .map(|e| kit::banner(Tone::Bad, t("הפעולה לא בוצעה"), Some(t(e))));
        let page = kit::groups().child(tabs).children(done).children(failed);
        match &self.data {
            None => page,
            Some(Err(e)) => page.child(kit::banner(
                Tone::Bad,
                t("אי אפשר להציג את ההפקדות"),
                Some(t(e)),
            )),
            Some(Ok(data)) => match self.tab {
                Tab::New if data.ready() => page
                    .child(self.controls(data, cx))
                    .child(self.till(data, cx))
                    .child(kit::note(t(KEYS))),
                Tab::New => page.child(self.setup(data, cx)),
                Tab::Cheques => page.child(self.cheques(data, cx)),
                Tab::Report => page.child(self.report(data, cx)),
            },
        }
    }

    fn setup(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let new_bank = data.banks.is_empty();
        let needed = [
            data.payments.cash.is_none(),
            data.payments.cheque.is_none(),
            new_bank,
        ];
        let pickers = [CASH, CHEQUE, BANK]
            .into_iter()
            .filter(|&role| needed[role])
            .map(|role| kit::labelled(ROLES[role].0, div().child(self.pickers[role].clone())));
        let numbers = ["מספר בנק", "סניף", "מספר חשבון"]
            .into_iter()
            .zip(&self.numbers)
            .map(|(label, field)| kit::labelled(label, div().w(px(140.)).child(field.clone())));
        let save = kit::button("deposit-setup", t("שמירה והמשך להפקדה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.save_setup(cx)));
        let bank = new_bank.then(|| {
            kit::col()
                .gap(px(th::S_8))
                .child(kit::strong(t("חשבון הבנק שמפקידים אליו")))
                .child(kit::filter_bar().children(numbers))
        });
        kit::card()
            .child(kit::heading(t("לפני ההפקדה הראשונה")))
            .child(kit::note(t(
                "כל הפקדה נרשמת ביומן. בוחרים חשבון קיים, או משאירים \"חשבון חדש\" והוא ייפתח בשמירה",
            )))
            .child(kit::filter_bar().children(pickers))
            .children(bank)
            .child(kit::row().child(save))
    }

    fn controls(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let kinds = kit::combo(
            "deposit-kind",
            kit::choices(KINDS.map(|k| t(k.label()))),
            self.kind,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.kind = i;
                    this.marked.clear();
                    this.done = None;
                    this.failed = None;
                    this.reload(cx);
                })
            },
        );
        let view = cx.entity();
        let banks = data.banks.iter().map(|card| t(&account_label(card)));
        let banks = kit::combo(
            "deposit-bank",
            kit::choices(banks),
            self.bank,
            move |i, _, cx| {
                view.update(cx, |this, cx| {
                    this.bank = i;
                    cx.notify();
                })
            },
        );
        let deferred = (KINDS[self.kind] == DepositKind::Cheque).then(|| {
            let switch = kit::toggle("deposit-deferred", self.deferred).on_click(cx.listener(
                |this, _, _, cx| {
                    this.deferred = !this.deferred;
                    this.reload(cx);
                },
            ));
            kit::labelled("להציג צ'קים דחויים", div().child(switch))
        });
        let row = kit::filter_bar()
            .child(kit::labelled("סוג", div().w(px(140.)).child(kinds)))
            .child(kit::labelled("חשבון בנק", div().w(px(360.)).child(banks)))
            .child(kit::labelled(
                "תאריך הפקדה",
                div().w(px(140.)).child(self.date.clone()),
            ))
            .children(deferred);
        let date_error = self.day_of(0).err();
        kit::card()
            .child(row)
            .children(date_error.map(|e| kit::small(t(&e)).text_color(th::danger())))
    }

    /// The lines that wait, their boxes, and the button that deposits the marked ones.
    fn till(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let items = self.offered(data);
        let cheques = KINDS[self.kind] == DepositKind::Cheque;
        if items.is_empty() {
            let why = if cheques {
                "אין בקופה צ'קים להפקדה עד התאריך הזה"
            } else {
                "אין בקופה מזומן להפקדה"
            };
            return kit::empty_state(Icon::Book, t(why), None);
        }
        let date = self.day_of(0).ok();
        let mut picked = Vec::new();
        let (mut count, mut total) = (0_usize, 0_i64);
        let rows: Vec<Vec<AnyElement>> = items
            .iter()
            .enumerate()
            .map(|(row, item)| {
                let marked = self.marked.contains(&item.id);
                if marked {
                    picked.push((row, kit::RowState::Selected));
                    count += 1;
                    total = total.saturating_add(item.amount);
                }
                let what = match item.cheque {
                    Some((number, bank, branch)) => {
                        let deferred = date.is_some_and(|d| item.date > d);
                        let text = format!(
                            "{}{}",
                            cheque_name(number, bank, branch),
                            if deferred { ", דחוי" } else { "" }
                        );
                        t(&text)
                    }
                    None => t(&format!("קבלה {}", ltr(item.source.receipt.to_string()))),
                };
                vec![
                    self.check(item.id, marked, cx),
                    kit::date(item.date).into_any_element(),
                    div().child(what).into_any_element(),
                    div().child(t(&item.party)).into_any_element(),
                    kit::money(item.amount).into_any_element(),
                ]
            })
            .collect();
        let (when, what) = if cheques {
            ("פירעון", "צ'ק (בנק-סניף)")
        } else {
            ("תאריך", "אסמכתא")
        };
        // The last heading is not empty, so the first column is not taken for actions.
        let headers = ["", when, what, "לקוח", "סכום"].map(t).to_vec();
        let table = kit::table_in(headers, &[0.3, 1.1, 1.8, 2.0, 1.1], &[1, 4], rows, &picked)
            .font_features(th::tabular());
        let sum = format!(
            "סומנו {} מתוך {}, סך הכול {}",
            ltr(count.to_string()),
            ltr(items.len().to_string()),
            ltr(ils(total))
        );
        let save = if count > 0 {
            kit::button("deposit-save", t("רישום ההפקדה"), Variant::Primary)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            kit::disabled_button("deposit-save", t("רישום ההפקדה"))
        };
        let foot = kit::row()
            .items_center()
            .gap(px(th::S_16))
            .child(save)
            .child(kit::strong(t(&sum)));
        // A plain column: `kit::col` would shrink the table to its content.
        let page = div().flex().flex_col().gap(px(th::S_12));
        page.child(table).child(foot)
    }

    fn check(&self, id: i64, marked: bool, cx: &mut Context<Self>) -> AnyElement {
        kit::tabbable(div().id(("deposit-line", id as u64)))
            .when_some(self.checks.get(&id), |d, focus| d.track_focus(focus))
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(th::S_4))
            .border_1()
            .border_color(th::line_strong())
            .bg(if marked { th::signal() } else { th::surface() })
            .cursor_pointer()
            .hover(|s| s.border_color(th::signal()))
            .children(marked.then(|| kit::icon(Icon::Check, 14., th::on_signal())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
            .into_any_element()
    }

    fn cheques(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let switch = kit::toggle("deposit-every-cheque", self.every_cheque).on_click(cx.listener(
            |this, _, _, cx| {
                this.every_cheque = !this.every_cheque;
                cx.notify();
            },
        ));
        let controls = kit::card().child(
            kit::filter_bar().child(kit::labelled("להציג גם צ'קים שנסגרו", div().child(switch))),
        );
        let shown: Vec<&ChequeRow> = data
            .cheques
            .iter()
            .filter(|row| self.every_cheque || row.state == ChequeState::Open)
            .collect();
        if shown.is_empty() {
            let why = "אין צ'קים פתוחים. צ'ק שיירשם בקבלה יופיע כאן";
            return kit::groups()
                .child(controls)
                .child(kit::empty_state(Icon::Book, t(why), None));
        }
        let sum = |direction| {
            let of = shown.iter().filter(|r| r.cheque.direction == direction);
            of.fold(0_i64, |sum, r| sum.saturating_add(r.cheque.amount))
        };
        let sums = format!(
            "נכנסים {}, יוצאים {}",
            ltr(ils(sum(ChequeDirection::Received))),
            ltr(ils(sum(ChequeDirection::Issued)))
        );
        let rows = shown
            .iter()
            .map(|row| {
                let cheque = &row.cheque;
                let number = cheque_name(cheque.number, cheque.bank, cheque.branch);
                let direction = match cheque.direction {
                    ChequeDirection::Received => "נכנס",
                    ChequeDirection::Issued => "יוצא",
                };
                let (state, tone) = state_name(row);
                vec![
                    kit::date(cheque.due).into_any_element(),
                    div().child(t(&number)).into_any_element(),
                    div().child(t(direction)).into_any_element(),
                    div().child(t(&cheque.party)).into_any_element(),
                    kit::money(cheque.amount).into_any_element(),
                    kit::status(t(state), tone).into_any_element(),
                ]
            })
            .collect();
        let headers = [
            "פירעון",
            "צ'ק (בנק-סניף)",
            "כיוון",
            "לקוח או מוטב",
            "סכום",
            "מצב",
        ]
        .map(t)
        .to_vec();
        let table = kit::table(headers, &[1.1, 1.6, 0.7, 1.8, 1.1, 1.0], &[0, 4], rows)
            .font_features(th::tabular());
        kit::groups()
            .child(controls)
            .child(kit::strong(t(&sums)))
            .child(table)
    }

    fn report(&self, data: &Loaded, cx: &mut Context<Self>) -> Div {
        let dated = |label: &str, field: &Entity<Field>| {
            kit::labelled(label, div().w(px(140.)).child(field.clone()))
        };
        let controls = kit::card().child(
            kit::filter_bar()
                .child(dated("מתאריך", &self.from))
                .child(dated("עד תאריך", &self.to)),
        );
        let list = match &self.listed {
            Ok(list) => list,
            Err(e) => {
                return kit::groups().child(controls).child(kit::banner(
                    Tone::Bad,
                    t("אי אפשר להציג את ההפקדות"),
                    Some(t(e)),
                ));
            }
        };
        if list.is_empty() {
            return kit::groups().child(controls).child(kit::empty_state(
                Icon::Book,
                t("אין הפקדות בתקופה"),
                None,
            ));
        }
        let live = list.iter().filter(|d| d.cancelled_on.is_none());
        let total = live.fold(0_i64, |sum, d| sum.saturating_add(d.total));
        let rows = list
            .iter()
            .map(|deposit| {
                let (kind, number) = (deposit.kind, deposit.number);
                let id = u64::from(number) << 1 | u64::from(kind == DepositKind::Cash);
                let account = data
                    .banks
                    .iter()
                    .find(|b| b.account == deposit.bank_account);
                let account: SharedString = match account {
                    Some(card) => t(&account_label(card)),
                    None => ltr(deposit.bank_account.number.to_string()).into(),
                };
                let (state, action) = if deposit.cancelled_on.is_some() {
                    let again =
                        kit::button(("deposit-again", id), t("הפקדה מחדש"), Variant::Subtle)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.redeposit(kind, number, cx)),
                            );
                    (kit::status(t("בוטלה"), Tone::Warn), again)
                } else {
                    let cancel = kit::button(("deposit-cancel", id), t("ביטול"), Variant::Subtle)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask(kind, number, window, cx)
                        }));
                    (kit::status(t("רשומה"), Tone::Ok), cancel)
                };
                let name = format!("{} {}", kind.label(), ltr(number.to_string()));
                vec![
                    kit::date(deposit.date).into_any_element(),
                    div().child(t(&name)).into_any_element(),
                    div().child(account).into_any_element(),
                    div()
                        .child(t(&ltr(deposit.lines.len().to_string())))
                        .into_any_element(),
                    kit::money(deposit.total).into_any_element(),
                    state.into_any_element(),
                    action.into_any_element(),
                ]
            })
            .collect();
        let mut headers = ["תאריך", "הפקדה", "חשבון בנק", "שורות", "סכום", "מצב"]
            .map(t)
            .to_vec();
        headers.push("".into());
        let table = kit::table(
            headers,
            &[1.1, 1.1, 3.0, 0.6, 1.1, 0.9, 1.1],
            &[0, 3, 4],
            rows,
        )
        .font_features(th::tabular());
        let sum = format!("סך הפקדות שלא בוטלו: {}", ltr(ils(total)));
        kit::groups()
            .child(controls)
            .child(kit::strong(t(&sum)))
            .child(table)
    }

    /// The cancellation question, while it is open.
    pub fn dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let ask = self.cancel.as_ref()?;
        let confirm = kit::button("deposit-confirm", t("ביטול ההפקדה"), Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)));
        let back = kit::button("deposit-back", t("חזרה"), Variant::Standard).on_click(cx.listener(
            |this, _, _, cx| {
                this.cancel = None;
                cx.notify();
            },
        ));
        let row = |label: &str, width: f32, field: &Entity<Field>| {
            let boxed = div().w(px(width)).child(field.clone());
            div().px(px(th::S_16)).child(kit::labelled(label, boxed))
        };
        let mut rows = vec![
            row("תאריך הביטול", 140., &ask.date),
            row("סיבה", 360., &ask.reason),
        ];
        if ask.matched {
            let warning =
                "ההפקדה מותאמת לדף הבנק. בצ'ק שחזר אפשר להמשיך; לתיקון טעות מבטלים קודם את ההתאמה";
            rows.push(
                div()
                    .px(px(th::S_16))
                    .child(kit::status(t(warning), Tone::Warn)),
            );
        }
        let title = format!(
            "ביטול הפקדת {} {}",
            ask.kind.label(),
            ltr(ask.number.to_string())
        );
        let view = cx.entity();
        let dialog = kit::form_dialog(
            "deposit-ask",
            &self.dialog_focus,
            t(&title),
            [back, confirm],
            ask.failed.as_deref().map(t),
            rows,
            move |cx| {
                view.update(cx, |this, cx| {
                    this.cancel = None;
                    cx.notify();
                })
            },
        );
        Some(
            dialog.capture_key_down(cx.listener(|this, event, window, cx| {
                let taken = match doc_new::form_key(event, cx) {
                    Some(FormKey::Save) => {
                        this.confirm(cx);
                        true
                    }
                    Some(FormKey::Next) => this.cancel.as_ref().is_some_and(|ask| {
                        let boxes = [ask.date.focus_handle(cx), ask.reason.focus_handle(cx)];
                        doc_new::walk_boxes(&boxes, window, cx)
                    }),
                    _ => false,
                };
                if taken {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            })),
        )
    }
}

/// A bank account and received cheques, one of them deferred, unless cheques already wait.
fn sample(book: &BookDb, today: NaiveDate) -> Result<(), Box<dyn std::error::Error>> {
    use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
    use chrono::Days;

    if book.list_bank_accounts()?.is_empty() {
        let account = BankAccount {
            bank: 12,
            branch: 600,
            number: 123_456,
        };
        book.open_bank_account(account, ROLES[BANK].2, "עו\"ש ראשי")?;
    }
    if waiting_cheques(&book.cheques()?).next().is_some() {
        return Ok(());
    }
    let customer = book
        .list_customers()?
        .first()
        .map(|card| card.id)
        .ok_or("no customer")?;
    let received = today - Days::new(10);
    for (number, amount, due) in [
        (50_101, 240_000, today - Days::new(6)),
        (50_102, 118_000, today - Days::new(3)),
        (50_103, 75_500, today),
        (50_104, 310_000, today + Days::new(20)),
    ] {
        let cheque = Cheque {
            bank: 10,
            branch: 800,
            number,
            due,
        };
        book.add_receipt(
            &ReceiptContent {
                date: received,
                customer,
                notes: String::new(),
                payments: vec![Payment {
                    method: PaymentMethod::Cheque(cheque),
                    amount,
                }],
            },
            &[],
        )?;
    }
    Ok(())
}

#[cfg(test)]
impl Deposits {
    pub fn sample(&mut self, today: NaiveDate, cx: &mut Context<Self>) {
        sample(&self.open().unwrap(), today).unwrap();
        self.reload(cx);
    }

    /// How many lines are marked, and whether the accounts are still asked for.
    pub fn state(&self) -> (usize, bool) {
        let ready = matches!(&self.data, Some(Ok(data)) if data.ready());
        (self.marked.len(), !ready)
    }

    pub fn type_bank(&mut self, numbers: [&str; 3], cx: &mut Context<Self>) {
        for (field, text) in self.numbers.iter().zip(numbers) {
            field.update(cx, |f, cx| f.set(text, cx));
        }
    }
}
