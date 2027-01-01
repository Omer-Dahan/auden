//! The window's frame: the launcher of all businesses, or one business's workspace with the
//! category bar across the top and the page under it.

use crate::backup::{self, Answer, Backups, Closing};
use crate::bank::{self, Banking};
use crate::brand;
use crate::card_match::CardMatching;
use crate::customers::Customers;
use crate::dashboard;
use crate::deposits::{self, Deposits};
use crate::documents::Documents;
use crate::donor_summary::DonorSummaries;
use crate::expenses::Expenses;
use crate::gallery::Gallery;
use crate::home;
use crate::import::{self, Import};
use crate::journal::{self, Journal};
use crate::kit::{self, t};
use crate::launcher::{self, Launcher};
use crate::ledger::{self, Ledger};
use crate::menubar::{Menubar, Target};
use crate::receipts::Receipts;
use crate::reports::Reports;
use crate::restore::{self, Restore};
use crate::sales_reports::SalesReports;
use crate::settings::Settings;
use crate::supplier_payments::SupplierPayments;
use crate::theme as th;
use std::path::PathBuf;

use auden_store::{BackupWarning, OnClose};
use chrono::Datelike;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, Window, WindowControlArea, div,
    prelude::*, px,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Customers,
    Journal,
    Documents,
    Receipts,
    Deposits,
    Donations,
    Expenses,
    SupplierPayment,
    CardMatch,
    Bank,
    Reports,
    Ledger,
    Sales,
    Settings,
    Import,
    Backup,
}

impl Page {
    const ALL: [Page; 17] = [
        Page::Home,
        Page::Customers,
        Page::Journal,
        Page::Documents,
        Page::Receipts,
        Page::Deposits,
        Page::Donations,
        Page::Expenses,
        Page::SupplierPayment,
        Page::CardMatch,
        Page::Bank,
        Page::Sales,
        Page::Reports,
        Page::Ledger,
        Page::Settings,
        Page::Import,
        Page::Backup,
    ];

    fn name(self) -> &'static str {
        match self {
            Page::Home => "בית",
            Page::Customers => "לקוחות",
            Page::Journal => "פקודות יומן",
            Page::Documents => "מסמכים",
            Page::Receipts => "קבלות",
            Page::Deposits => "הפקדות וצ'קים",
            Page::Donations => "ריכוז תרומות",
            Page::Expenses => "חשבוניות הוצאה",
            Page::SupplierPayment => "תשלום לספק",
            Page::CardMatch => "התאמת כרטיסים",
            Page::Bank => "בנק",
            Page::Reports => "דוחות",
            Page::Ledger => "כרטסת",
            Page::Sales => "דוחות מכירות",
            Page::Settings => "הגדרות",
            Page::Import => "יבוא נתונים",
            Page::Backup => "גיבוי",
        }
    }

    /// The line under the title.
    fn subtitle(self) -> String {
        match self {
            Page::Home => today_line(chrono::Local::now().date_naive()),
            Page::Customers => "כרטיסי הלקוחות, פרטי קשר ויתרות".to_owned(),
            Page::Journal => "רשימת הפקודות, צד חובה וצד זכות".to_owned(),
            Page::Documents => "חשבוניות ושאר המסמכים שהופקו".to_owned(),
            Page::Donations => "תרומות לפי תורם ושנת מס, ומכתב לתורם".to_owned(),
            Page::Receipts => "תקבולים מלקוחות וסגירת מסמכים".to_owned(),
            Page::Deposits => "מה שבקופה בדרך לבנק".to_owned(),
            Page::Expenses => "חשבוניות שהתקבלו מספקים".to_owned(),
            Page::SupplierPayment => "רישום תשלום לספק".to_owned(),
            Page::CardMatch => "סגירת חובה מול זכות באותו חשבון".to_owned(),
            Page::Bank => "דף הבנק מול כרטיס הנהלת החשבונות".to_owned(),
            Page::Reports => "מאזן בוחן, רווח והפסד, מע\"מ וגיול חובות".to_owned(),
            Page::Sales => "מכירות לפי חודש, לקוח ופריט".to_owned(),
            Page::Ledger => "תנועות החשבון ויתרה מצטברת".to_owned(),
            Page::Settings => "מע\"מ, שנת מס, פרטים להדפסה ומסך הבית".to_owned(),
            Page::Import => "העברת נתונים מתוכנה אחרת".to_owned(),
            Page::Backup => "קובץ אחד לעסק, נבדק כשהוא נכתב".to_owned(),
        }
    }

    /// The category of the bar this page belongs to.
    fn category(self) -> Option<usize> {
        match self {
            Page::Home => None,
            Page::Customers
            | Page::Journal
            | Page::Expenses
            | Page::SupplierPayment
            | Page::CardMatch
            | Page::Bank => Some(0),
            Page::Documents | Page::Sales => Some(1),
            Page::Receipts | Page::Deposits | Page::Donations => Some(2),
            Page::Reports | Page::Ledger => Some(3),
            Page::Settings => Some(4),
            Page::Import | Page::Backup => Some(5),
        }
    }

    /// Where the page lies along the category bar: home, then each category's pages.
    fn rank(self) -> (usize, usize) {
        let category = self.category().map_or(0, |c| c + 1);
        let within = Page::ALL.into_iter().position(|p| p == self);
        (category, within.unwrap_or_default())
    }

    /// The menu command that leads to this page, for a page only one command leads to.
    fn command(self) -> Option<Target> {
        Some(match self {
            Page::Customers => Target::Customers,
            Page::Journal => Target::Journal,
            Page::Documents => Target::Documents,
            Page::Receipts => Target::Receipts,
            Page::Donations => Target::Donations,
            Page::Expenses => Target::Expenses,
            Page::SupplierPayment => Target::SupplierPayment,
            Page::Settings => Target::Settings,
            Page::Import => Target::Import,
            Page::Ledger => Target::Ledger,
            Page::Home
            | Page::CardMatch
            | Page::Bank
            | Page::Reports
            | Page::Sales
            | Page::Deposits
            | Page::Backup => {
                return None;
            }
        })
    }

    /// Scroll position is kept per page under this id, and `AUDEN_PAGE` names it.
    fn id(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Customers => "customers",
            Page::Journal => "journal",
            Page::Documents => "documents",
            Page::Receipts => "receipts",
            Page::Deposits => "deposits",
            Page::Donations => "donations",
            Page::Expenses => "expenses",
            Page::SupplierPayment => "supplier-payment",
            Page::CardMatch => "card-match",
            Page::Bank => "bank",
            Page::Reports => "reports",
            Page::Ledger => "ledger",
            Page::Sales => "sales",
            Page::Settings => "settings",
            Page::Import => "import",
            Page::Backup => "backup",
        }
    }
}

/// What a screen does with a key, before or after the focused control sees it.
type Hook<V> = fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>);

/// `el` with the keys of the screen drawn in it.
fn keyed<V: 'static>(el: Div, view: &Entity<V>, first: Hook<V>, escape: Hook<V>) -> Div {
    let (early, late) = (view.clone(), view.clone());
    el.capture_key_down(move |event, window, cx| {
        early.update(cx, |view, cx| first(view, event, window, cx))
    })
    .on_key_down(move |event, window, cx| {
        late.update(cx, |view, cx| escape(view, event, window, cx))
    })
}

pub struct Shell {
    /// On the launcher no business is entered and there is no category bar.
    in_launcher: bool,
    page: Page,
    /// The last move went further along the navigation: the side the page enters from.
    forward: bool,
    dashboard: Result<dashboard::Data, String>,
    source: home::Source,
    launcher: Entity<Launcher>,
    customers: Entity<Customers>,
    journal: Entity<Journal>,
    documents: Entity<Documents>,
    receipts: Entity<Receipts>,
    deposits: Entity<Deposits>,
    donations: Entity<DonorSummaries>,
    expenses: Entity<Expenses>,
    payments: Entity<SupplierPayments>,
    matching: Entity<CardMatching>,
    bank: Entity<Banking>,
    reports: Entity<Reports>,
    ledger: Entity<Ledger>,
    sales: Entity<SalesReports>,
    settings: Entity<Settings>,
    import: Entity<Import>,
    backups: Entity<Backups>,
    restore: Entity<Restore>,
    /// What the home screen says about the backups of the entered business.
    backup_warning: Option<BackupWarning>,
    /// The demo is thrown away, so closing it backs nothing up.
    close_backup: bool,
    closing: Option<Closing>,
    /// Counts the answers, so that a backup that finishes after one is ignored.
    close_run: u32,
    /// The focus handles of the closing question: back up, close, stay.
    close_buttons: [FocusHandle; 3],
    menubar: Entity<Menubar>,
    /// The shortcuts sheet, while open: what had the focus before it.
    help: Option<Option<FocusHandle>>,
    help_close: FocusHandle,
    /// `AUDEN_PAGE=kit`: the components gallery, which no command of the app leads to.
    gallery: Option<Entity<Gallery>>,
    focus: FocusHandle,
    /// What is under the category bar: the focus lands on its first control.
    page_focus: FocusHandle,
    /// The page changed, and the focus moves into it once it is drawn.
    landing: bool,
}

impl Shell {
    /// A page id enters the open book's workspace there; anything else opens the launcher.
    pub fn new(
        source: home::Source,
        page: &str,
        dialog: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut source = source;
        let demo = std::env::var("AUDEN_DEMO").is_ok_and(|v| v == "1");
        let restoring = sample_restore(&mut source, dialog, demo);
        if demo && dialog == "copy" {
            source.copy = Some(crate::documents::day(chrono::Local::now().date_naive()));
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let page_focus = cx.focus_handle();
        // What had the focus is gone: a form or a question closed, or a view took another's place.
        cx.on_focus_lost(window, |this, window, cx| {
            // A form that is still open keeps the focus inside it; the root would leave it nowhere.
            let open = window.focus_lost_restore_target(cx);
            let open = open.filter(|handle| *handle != this.focus);
            let target = open.unwrap_or_else(|| this.page_focus.clone());
            let lost = window.focused(cx);
            // This runs inside the draw, where moving the focus asks for no frame to show it.
            cx.defer_in(window, move |_, window, cx| {
                // A new form has put the focus on its own box meanwhile.
                if window.focused(cx) != lost {
                    return;
                }
                window.focus(&target, cx);
                window.focus_next(cx);
            });
        })
        .detach();
        let gallery = (page == "kit").then(|| cx.new(Gallery::new));
        let page = Page::ALL.into_iter().find(|p| p.id() == page);
        // A copy is opened to look at its book, not at a list of one business.
        let page = page.or_else(|| source.copy.is_some().then_some(Page::Home));
        let in_launcher = page.is_none() || source.book.is_none();
        let page = page.unwrap_or(Page::Home);
        let launcher = cx.new(|cx| Launcher::new(source.db.clone(), cx));
        cx.observe(&launcher, |_, _, cx| cx.notify()).detach();
        let customers = cx.new(|cx| Customers::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&customers, |_, _, cx| cx.notify()).detach();
        let journal = cx.new(|cx| Journal::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&journal, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&journal, |this, _, &event, cx| this.follow(event, cx))
            .detach();
        let documents = cx.new(|cx| Documents::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&documents, |_, _, cx| cx.notify()).detach();
        let receipts = cx.new(|_| Receipts::new(source.db.clone(), source.book.clone()));
        cx.observe(&receipts, |_, _, cx| cx.notify()).detach();
        let deposits = cx.new(|cx| Deposits::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&deposits, |_, _, cx| cx.notify()).detach();
        let donations =
            cx.new(|cx| DonorSummaries::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&donations, |_, _, cx| cx.notify()).detach();
        let expenses = cx.new(|cx| Expenses::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&expenses, |_, _, cx| cx.notify()).detach();
        let payments =
            cx.new(|cx| SupplierPayments::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&payments, |_, _, cx| cx.notify()).detach();
        let matching = cx.new(|cx| CardMatching::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&matching, |_, _, cx| cx.notify()).detach();
        let bank = cx.new(|cx| Banking::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&bank, |_, _, cx| cx.notify()).detach();
        let reports = cx.new(|cx| Reports::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&reports, |_, _, cx| cx.notify()).detach();
        let ledger = cx.new(|cx| Ledger::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&ledger, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&ledger, |this, _, &event, cx| match event {
            ledger::Event::Entry(id) => this.open_entry(id, cx),
            ledger::Event::Journal => this.show(Page::Journal, cx),
        })
        .detach();
        let sales = cx.new(|cx| SalesReports::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&sales, |_, _, cx| cx.notify()).detach();
        let settings = cx.new(|cx| Settings::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let import = cx.new(|cx| Import::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&import, |_, _, cx| cx.notify()).detach();
        let backups = cx.new(|_| Backups::new(source.db.clone(), source.book.clone()));
        cx.observe(&backups, |_, _, cx| cx.notify()).detach();
        let restore = cx.new(|cx| Restore::new(source.db.clone(), cx));
        cx.observe(&restore, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&backups, |this, _, event, cx| {
            let Some(number) = this.entered().map(str::to_owned) else {
                return;
            };
            this.restore.update(cx, |view, cx| match event {
                backup::Ask::Restore => view.open(Some(&number), cx),
                backup::Ask::RestoreFile(file) => view.open_file(&number, file.clone(), cx),
            });
        })
        .detach();
        cx.subscribe_in(&restore, window, |this, _, event, window, cx| match event {
            restore::Event::Changed(number) => this.restored(number, cx),
            restore::Event::Closed => {
                if this.in_launcher {
                    this.launcher.update(cx, |view, cx| view.land_again(cx));
                } else {
                    window.focus(&this.page_focus, cx);
                    window.focus_next(cx);
                }
            }
        })
        .detach();
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            // A shell that is gone has nothing left to keep.
            shell
                .update(cx, |shell, cx| shell.should_close(window, cx))
                .unwrap_or(true)
        });
        cx.subscribe(&bank, |this, _, event: &bank::Event, cx| {
            let bank::Event::Import(account) = *event else {
                this.show(Page::Settings, cx);
                this.settings.update(cx, |view, cx| view.show_assistant(cx));
                return;
            };
            this.show(Page::Import, cx);
            this.import.update(cx, |view, cx| {
                view.start_statement(account, cx);
                view.choose_statement(cx);
            });
        })
        .detach();
        cx.subscribe(&import, |this, _, event, cx| match event {
            import::Event::Bank => this.show(Page::Bank, cx),
        })
        .detach();
        let menubar = cx.new(Menubar::new);
        cx.observe(&menubar, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&menubar, window, |this, _, &target, window, cx| {
            // The category that had the focus is done.
            this.arrive(target, window, cx);
        })
        .detach();
        cx.subscribe(&launcher, |this, _, event, cx| {
            if matches!(event, launcher::Event::Restore) {
                this.restore.update(cx, |view, cx| view.open(None, cx));
            }
            if let launcher::Event::Selected(number) = event {
                kit::close_menu();
                this.in_launcher = false;
                this.forward = true;
                this.source.book = Some(number.clone());
                this.page = Page::Home;
                this.open_books(number, cx);
                this.backup_warning = this.read_warning();
            }
            this.dashboard = load_dashboard(&this.source);
            cx.notify();
        })
        .detach();
        if in_launcher && matches!(dialog, "add" | "invalid") {
            launcher.update(cx, |view, cx| {
                view.open_form(window, cx);
                if dialog == "invalid" {
                    view.fill_invalid_sample(cx);
                }
            });
        }
        if in_launcher && matches!(dialog, "menu" | "edit" | "delete" | "filter" | "nomatch") {
            launcher.update(cx, |view, cx| view.script_first(dialog, window, cx));
        }
        if !in_launcher && page == Page::Customers {
            customers.update(cx, |view, cx| match dialog {
                "detail" => view.show_first(cx),
                "add" => view.open_form(window, cx),
                "invalid" => {
                    view.open_form(window, cx);
                    view.fill_invalid_sample(cx);
                }
                _ => {}
            });
        }
        if !in_launcher && page == Page::Journal && dialog == "detail" {
            journal.update(cx, |view, cx| view.show_first(cx));
        }
        if !in_launcher && demo && page == Page::Journal && dialog.starts_with("closed") {
            let detail = dialog == "closed-detail";
            journal.update(cx, |view, cx| view.show_closed(detail, cx));
        }
        if !in_launcher && page == Page::Journal && matches!(dialog, "reverse" | "bulk") {
            journal.update(cx, |view, cx| view.script_action(dialog, window, cx));
        }
        if !in_launcher && page == Page::Journal && dialog.starts_with("new") {
            journal.update(cx, |view, cx| view.script(dialog, window, cx));
        }
        if !in_launcher && page == Page::Journal && dialog.starts_with("picker") {
            let search = dialog == "picker-search";
            journal.update(cx, |view, cx| view.show_picker(search, window, cx));
        }
        if !in_launcher && page == Page::Documents {
            documents.update(cx, |view, cx| match dialog {
                "detail" => view.show_first(cx),
                "new" => view.start_new(cx),
                "new-filled" | "new-issued" => {
                    view.start_new(cx);
                    view.fill_new(dialog == "new-issued", cx);
                }
                _ => {}
            });
        }
        if !in_launcher && page == Page::Receipts {
            receipts.update(cx, |view, cx| match dialog {
                "new" => view.start_new(cx),
                "new-filled" | "new-saved" => {
                    view.fill_sample(cx);
                    if dialog == "new-saved" {
                        view.save(cx);
                    }
                }
                step if demo && step.starts_with("donation") => view.fill_donation_sample(step, cx),
                _ => {}
            });
        }
        if !in_launcher && page == Page::Deposits {
            deposits.update(cx, |view, cx| view.script(dialog, window, cx));
        }
        if !in_launcher && demo && page == Page::Donations {
            donations.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Expenses {
            expenses.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::CardMatch {
            matching.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Bank {
            bank.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Reports {
            reports.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Ledger {
            ledger.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Sales {
            sales.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Settings && (demo || dialog != "donation") {
            settings.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Import {
            import.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Backup {
            backups.update(cx, |view, cx| view.script(dialog, cx));
        }
        if let Some(folder) = restoring {
            let book = source.book.as_deref().unwrap_or_default();
            restore.update(cx, |view, cx| view.script(dialog, &folder, book, cx));
        }
        let dashboard = load_dashboard(&source);
        let source_is_real = source.copy.is_none();
        let mut shell = Shell {
            help: None,
            help_close: cx.focus_handle().tab_stop(true),
            in_launcher,
            page,
            forward: !in_launcher,
            dashboard,
            source,
            launcher,
            customers,
            journal,
            documents,
            receipts,
            deposits,
            donations,
            expenses,
            payments,
            matching,
            bank,
            reports,
            ledger,
            sales,
            settings,
            import,
            backups,
            restore,
            backup_warning: None,
            // A copy for checking is thrown away, like the demo.
            close_backup: !demo && source_is_real,
            closing: None,
            close_run: 0,
            close_buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            menubar,
            gallery,
            focus,
            page_focus,
            landing: false,
        };
        if dialog == "help" {
            shell.open_help(window, cx);
        }
        if !shell.in_launcher {
            shell.backup_warning = shell.read_warning();
        }
        if demo && !shell.in_launcher {
            let last = chrono::Local::now().date_naive() - chrono::Days::new(9);
            let failed = || Closing::Failed("אין הרשאה לכתוב בתיקיית הגיבויים".to_owned());
            match dialog {
                "backup-old" => shell.backup_warning = Some(BackupWarning::Old(Some(last))),
                "closing" => shell.ask_close(Closing::Running, window, cx),
                "close-ask" => shell.ask_close(Closing::Ask, window, cx),
                "close-failed" => shell.ask_close(failed(), window, cx),
                _ => {}
            }
        }
        shell
    }

    /// Points every page at the book of `number`, dropping what they read before.
    fn open_books(&mut self, number: &str, cx: &mut Context<Self>) {
        self.customers
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.journal
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.documents
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.receipts
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.deposits
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.donations
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.expenses
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.payments
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.matching
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.bank
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.reports
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.sales
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.ledger
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.settings
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.import
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
        self.backups
            .update(cx, |view, cx| view.open_book(Some(number.to_owned()), cx));
    }

    /// The restore wrote this business: what is on screen may describe the old book.
    fn restored(&mut self, number: &str, cx: &mut Context<Self>) {
        self.launcher.update(cx, |view, cx| {
            view.reload();
            cx.notify();
        });
        if self.entered() == Some(number) {
            self.open_books(number, cx);
            self.backups.update(cx, |view, cx| view.visit(cx));
            self.dashboard = load_dashboard(&self.source);
            self.backup_warning = self.read_warning();
        }
        cx.notify();
    }

    /// The open business, unless the launcher is shown.
    fn entered(&self) -> Option<&str> {
        self.source.book.as_deref().filter(|_| !self.in_launcher)
    }

    /// The demo has no backups and would always warn.
    fn read_warning(&self) -> Option<BackupWarning> {
        let number = self.source.book.as_deref().filter(|_| self.close_backup)?;
        backup::warning(&self.source.db, number)
    }

    fn on_close_setting(&self, number: &str) -> OnClose {
        let settings = backup::run(&self.source.db, number, |db, _| db.backup_settings());
        settings.map(|s| s.on_close).unwrap_or_default()
    }

    /// Whether the window may close now. A changed book is backed up first, and the window is
    /// then closed from here.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing.is_some() {
            return false;
        }
        self.bank.update(cx, |view, cx| view.cancel_search(cx));
        let Some(number) = self.entered().filter(|_| self.close_backup) else {
            return true;
        };
        match self.on_close_setting(number) {
            OnClose::Never => true,
            OnClose::Always => {
                self.close_with_backup(window, cx);
                false
            }
            OnClose::Ask => {
                let needed = backup::run(&self.source.db, number, |db, number| {
                    db.backup_needed(number)
                });
                // A comparison that failed leaves the question to the backup itself.
                if needed == Ok(false) {
                    return true;
                }
                self.ask_close(Closing::Ask, window, cx);
                false
            }
        }
    }

    fn ask_close(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        self.menubar.update(cx, |bar, cx| bar.close(cx));
        self.help = None;
        // The safe choice: back up where it is offered, else stay.
        let [backup, _, stay] = &self.close_buttons;
        let first = match closing {
            Closing::Ask => backup,
            _ => stay,
        };
        window.focus(first, cx);
        self.closing = Some(closing);
        cx.notify();
    }

    fn close_with_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(number) = self.entered().map(str::to_owned) else {
            return window.remove_window();
        };
        self.close_run += 1;
        let run = self.close_run;
        self.ask_close(Closing::Running, window, cx);
        let db = self.source.db.clone();
        let job = cx.background_executor().spawn(async move {
            backup::run(&db, &number, |db, number| db.backup_if_changed(number))
        });
        cx.spawn_in(window, async move |shell, cx| {
            let outcome = job.await;
            // The shell is gone only when the window closed.
            let _ = shell.update_in(cx, |shell, window, cx| {
                if shell.close_run != run {
                    return;
                }
                match outcome {
                    Ok(_) => window.remove_window(),
                    Err(error) => shell.ask_close(Closing::Failed(error), window, cx),
                }
            });
        })
        .detach();
    }

    fn answer_close(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        match answer {
            Answer::Backup => self.close_with_backup(window, cx),
            Answer::Close => window.remove_window(),
            Answer::Stay => {
                self.close_run += 1;
                self.closing = None;
                window.focus(&self.page_focus, cx);
                window.focus_next(cx);
                cx.notify();
            }
        }
    }

    fn close_question(&self, cx: &mut Context<Self>) -> Option<Div> {
        let closing = self.closing.as_ref()?;
        let shell = cx.entity();
        let answer = move |answer, window: &mut Window, cx: &mut gpui::App| {
            shell.update(cx, |this, cx| this.answer_close(answer, window, cx))
        };
        Some(backup::close_question(closing, &self.close_buttons, answer))
    }

    /// Back up the entered business as it is left. A failure is logged, and the home screen says
    /// so on the next visit.
    fn back_up_on_leaving(&self) {
        let Some(number) = self.entered().filter(|_| self.close_backup) else {
            return;
        };
        if self.on_close_setting(number) == OnClose::Always {
            let _ = backup::run(&self.source.db, number, |db, number| {
                db.backup_if_changed(number)
            });
        }
    }

    /// Follow a global shortcut.
    fn run(&mut self, command: kit::Command, window: &mut Window, cx: &mut Context<Self>) {
        use kit::Command;
        let target = match command {
            Command::Help => return self.open_help(window, cx),
            Command::Home => Target::Home,
            Command::Businesses => Target::Launcher,
            Command::Customers => Target::Customers,
            Command::Journal => Target::Journal,
            Command::Documents => Target::Documents,
            Command::Receipts => Target::Receipts,
            Command::Expenses => Target::Expenses,
            Command::Bank => Target::Bank(bank::Tab::Statement),
            // No slug: the report that was chosen stays.
            Command::Reports => Target::Report(""),
            Command::Settings => Target::Settings,
            Command::Ledger => Target::Ledger,
            Command::Deposits => Target::Deposits(deposits::Tab::New),
            Command::Invoice => Target::NewDocument(0),
            Command::InvoiceReceipt => Target::NewDocument(1),
        };
        // Until a business is entered there is nothing to move between.
        if !self.in_launcher {
            self.menubar.update(cx, |bar, cx| bar.close(cx));
            self.arrive(target, window, cx);
        }
    }

    /// Go to `target`, with the focus on the first control there.
    fn arrive(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.landing = true;
        window.focus(&self.page_focus, cx);
        self.go(target, cx);
    }

    fn open_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        kit::close_menu();
        self.menubar.update(cx, |bar, cx| bar.close(cx));
        self.help = Some(window.focused(cx));
        window.focus(&self.help_close, cx);
        cx.notify();
    }

    fn help(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.help.as_ref()?;
        let screen: kit::ScreenKeys = match self.page {
            _ if self.in_launcher => &[
                ("Enter", "בחיפוש: כניסה לעסק הראשון"),
                ("↓  ·  ↑", "מעבר בין העסקים"),
                ("Esc", "ניקוי החיפוש"),
            ],
            Page::Journal => &[
                ("Enter", "לשדה הבא, ומהאחרון לשורה חדשה"),
                ("Ctrl+Enter", "שמירת הפקודה"),
                ("Ctrl+S", "שמירה כטיוטה"),
                ("Esc", "חזרה לרשימה"),
                ("F11", "בחירת חשבון"),
                ("F12", "העתקה מהשורה שמעל"),
                ("=", "השלמת הסכום לאיזון"),
            ],
            Page::Documents | Page::Receipts => &[
                ("Enter", "בטופס: לשדה הבא, ובחיפוש לקוח בחירת הראשון"),
                ("↓  ·  ↑", "מעבר בין ההצעות"),
                ("Ctrl+Enter", "שמירת הטופס"),
                ("Esc", "ביטול הטופס"),
            ],
            Page::CardMatch => &[
                ("↓  ·  ↑  ·  →  ·  ←", "מעבר בין השורות ובין הצדדים"),
                ("F11  ·  Ctrl+Enter", "התאמת השורות שסומנו"),
                ("Esc", "ניקוי הבחירה"),
            ],
            Page::Bank => &[
                ("↓  ·  ↑  ·  Home  ·  End", "מעבר בין שורות הדף"),
                ("Enter", "אישור הצעה, התאמה או ביטול התאמה של השורה"),
                ("Ctrl+Enter", "רישום הפקודה, ביטול ההתאמה, ובדוח ייצוא CSV"),
                ("Esc", "סגירת החלונית"),
            ],
            Page::Expenses => &[
                ("Enter", "בטופס: לשדה הבא, ומהאחרון לשורה חדשה"),
                ("Ctrl+Enter", "שמירת החשבונית"),
                ("Esc", "ביטול הטופס"),
            ],
            Page::SupplierPayment => &[
                ("Enter", "לשדה הבא"),
                ("Ctrl+Enter", "קליטת התשלום"),
                ("Esc", "ניקוי הטופס"),
            ],
            Page::Settings => &[
                ("Enter", "לשדה הבא"),
                ("Ctrl+Enter", "שמירה"),
                ("Esc", "ביטול השינויים"),
            ],
            Page::Deposits => &[
                ("Space", "סימון שורה להפקדה"),
                ("↓  ·  ↑  ·  Home  ·  End", "מעבר בין השורות"),
                ("Ctrl+Enter", "רישום ההפקדה"),
                ("Esc", "ניקוי הסימון"),
            ],
            Page::Ledger => &[
                ("F11", "בחירת חשבון"),
                ("↓  ·  ↑  ·  Home  ·  End", "מעבר בין השורות"),
                ("Enter", "פתיחת הפקודה של השורה"),
                ("Ctrl+Enter", "ייצוא CSV"),
            ],
            Page::Reports | Page::Sales => {
                &[("Enter", "מתאריך לתאריך"), ("Ctrl+Enter", "ייצוא CSV")]
            }
            Page::Import => &[("Ctrl+Enter", "לשלב הבא"), ("Esc", "שלב אחורה")],
            Page::Backup => &[
                ("Ctrl+Enter", "גיבוי עכשיו"),
                ("↓  ·  ↑  ·  Home  ·  End", "מעבר בין הגיבויים"),
                ("Enter", "שחזור מהגיבוי של השורה"),
            ],
            _ => &[],
        };
        let shell = cx.entity();
        let close = move |window: &mut Window, cx: &mut gpui::App| {
            shell.update(cx, |this, cx| {
                let before = this.help.take().flatten();
                window.focus(before.as_ref().unwrap_or(&this.page_focus), cx);
                cx.notify();
            })
        };
        let navigation = !self.in_launcher;
        Some(kit::help_sheet(&self.help_close, navigation, screen, close))
    }

    /// Show `page` with what is stored now.
    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        kit::close_menu();
        if page != self.page {
            self.forward = page.rank() > self.page.rank();
        }
        self.page = page;
        match page {
            Page::Home => {
                self.dashboard = load_dashboard(&self.source);
                self.backup_warning = self.read_warning();
            }
            Page::Backup => self.backups.update(cx, |view, cx| view.visit(cx)),
            Page::Customers => self.customers.update(cx, |view, cx| view.visit(cx)),
            Page::Journal => self.journal.update(cx, |view, cx| view.visit(cx)),
            Page::Documents => self.documents.update(cx, |view, cx| view.visit(cx)),
            Page::Receipts => self.receipts.update(cx, |view, cx| view.visit(cx)),
            Page::Deposits => self.deposits.update(cx, |view, cx| view.visit(cx)),
            Page::Donations => self.donations.update(cx, |view, cx| view.visit(cx)),
            Page::Expenses => self.expenses.update(cx, |view, cx| view.visit(cx)),
            Page::SupplierPayment => self.payments.update(cx, |view, cx| view.visit(cx)),
            Page::CardMatch => self.matching.update(cx, |view, cx| view.visit(cx)),
            Page::Bank => self.bank.update(cx, |view, cx| view.visit(cx)),
            Page::Reports => self.reports.update(cx, |view, cx| view.visit(cx)),
            Page::Sales => self.sales.update(cx, |view, cx| view.visit(cx)),
            Page::Ledger => self.ledger.update(cx, |view, cx| view.visit(cx)),
            Page::Settings => self.settings.update(cx, |view, cx| view.enter(cx)),
            // A source that was already read stays while the user looks elsewhere.
            Page::Import => {}
        }
        cx.notify();
    }

    /// Follow a command of the category bar.
    fn go(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Home => self.show(Page::Home, cx),
            Target::Launcher => {
                kit::close_menu();
                self.back_up_on_leaving();
                self.in_launcher = true;
                self.forward = false;
                self.launcher.update(cx, |view, cx| view.visit(cx));
                cx.notify();
            }
            Target::Customers => self.show(Page::Customers, cx),
            Target::Journal => self.show(Page::Journal, cx),
            Target::Documents => self.show(Page::Documents, cx),
            Target::NewDocument(kind) => {
                self.show(Page::Documents, cx);
                self.documents
                    .update(cx, |view, cx| view.start_new_of(kind, cx));
            }
            Target::Receipts => self.show(Page::Receipts, cx),
            Target::Donations => self.show(Page::Donations, cx),
            Target::Deposits(tab) => {
                self.show(Page::Deposits, cx);
                self.deposits.update(cx, |view, cx| view.enter(tab, cx));
            }
            Target::Expenses => self.show(Page::Expenses, cx),
            Target::SupplierPayment => self.show(Page::SupplierPayment, cx),
            Target::CardMatch(tab) => {
                self.show(Page::CardMatch, cx);
                self.matching.update(cx, |view, cx| view.show_tab(tab, cx));
            }
            Target::Bank(tab) => {
                self.show(Page::Bank, cx);
                self.bank.update(cx, |view, cx| view.show_tab(tab, cx));
            }
            Target::Report(slug) => {
                self.show(Page::Reports, cx);
                self.reports.update(cx, |view, cx| view.script(slug, cx));
            }
            Target::Sales(view_slug) => {
                self.show(Page::Sales, cx);
                self.sales.update(cx, |view, cx| view.script(view_slug, cx));
            }
            Target::Settings => self.show(Page::Settings, cx),
            Target::Ledger => self.show(Page::Ledger, cx),
            Target::Backup => self.show(Page::Backup, cx),
            Target::ForeignExport => {
                self.show(Page::Backup, cx);
                self.backups.update(cx, |view, cx| view.export_foreign(cx));
            }
            Target::Import => {
                self.import.update(cx, |view, cx| view.show_steps(cx));
                self.show(Page::Import, cx);
            }
        }
    }

    /// Go from a journal entry to what it was posted for.
    fn follow(&mut self, event: journal::Event, cx: &mut Context<Self>) {
        match event {
            journal::Event::Document(id) => {
                self.show(Page::Documents, cx);
                self.documents.update(cx, |view, cx| view.show(id, cx));
            }
            journal::Event::Receipts => self.show(Page::Receipts, cx),
            journal::Event::Expenses => self.show(Page::Expenses, cx),
            journal::Event::Ledger => {
                self.show(Page::Ledger, cx);
                self.ledger.update(cx, |view, _| view.come_back());
            }
        }
    }

    /// Show the entry of a ledger line, unless that would drop one that is being typed.
    fn open_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.journal.read(cx).unsaved(cx) {
            self.ledger.update(cx, |view, cx| view.refuse(cx));
            return;
        }
        self.show(Page::Journal, cx);
        self.journal
            .update(cx, |view, cx| view.show_from_ledger(id, cx));
    }

    /// The dashboard's quick actions, as the book's home layout has them.
    fn quick_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Without a book there is nothing to write into.
        let data = self.dashboard.as_ref().ok()?;
        let buttons = dashboard::action_buttons(&data.layout, Into::into);
        if buttons.is_empty() {
            return None;
        }
        let buttons = buttons.into_iter().map(|(id, button)| {
            if !dashboard::action_built(id) {
                return button.tab_stop(false).cursor_default();
            }
            button.on_click(cx.listener(move |this, _, _, cx| this.act(id, cx)))
        });
        let row = dashboard::action_row().children(buttons);
        Some(row.into_any_element())
    }

    /// Follow a quick action: a new form where it has one, else its page.
    fn act(&mut self, id: &str, cx: &mut Context<Self>) {
        match id {
            "new_invoice" => {
                self.show(Page::Documents, cx);
                self.documents.update(cx, |view, cx| view.start_new(cx));
            }
            "new_receipt" => {
                self.show(Page::Receipts, cx);
                self.receipts.update(cx, |view, cx| view.start_new(cx));
            }
            "new_deposit" => self.go(Target::Deposits(deposits::Tab::New), cx),
            "new_expense" => {
                self.show(Page::Expenses, cx);
                self.expenses.update(cx, |view, cx| view.start_new(cx));
            }
            "reports" => self.show(Page::Reports, cx),
            "customers" => self.show(Page::Customers, cx),
            _ => {}
        }
    }
}

fn today_line(today: chrono::NaiveDate) -> String {
    const DAYS: [&str; 7] = ["ראשון", "שני", "שלישי", "רביעי", "חמישי", "שישי", "שבת"];
    let day = DAYS[today.weekday().num_days_from_sunday() as usize];
    let date = kit::ltr(crate::documents::day(today));
    match day {
        "שבת" => format!("יום שבת, {date}"),
        _ => format!("יום {day}, {date}"),
    }
}

/// The window's title strip. On Windows it replaces the system's title bar, so it also carries
/// the drag area and the caption buttons.
fn title_strip(entered: Option<(&str, &str)>) -> Div {
    let name = brand::title(entered);
    let caption = |id: &'static str, icon: kit::Icon, area: WindowControlArea| {
        kit::ring_border(div().id(id))
            .w(px(44.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .window_control_area(area)
            .hover(kit::hover_card)
            .active(kit::press_box)
            .child(kit::icon(icon, 12., th::muted()))
    };
    let strip = kit::row()
        .h(px(th::STRIP_H))
        .flex_none()
        .w_full()
        .bg(th::frame());
    if !cfg!(windows) {
        return strip.child(name);
    }
    strip
        .child(
            div()
                .id("title-drag")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag)
                .child(name),
        )
        .child(caption(
            "minimize",
            kit::Icon::Minimize,
            WindowControlArea::Min,
        ))
        .child(caption(
            "maximize",
            kit::Icon::Maximize,
            WindowControlArea::Max,
        ))
        .child(caption("close", kit::Icon::Close, WindowControlArea::Close))
}

/// The demo states of a restore. Returns the folder of backups they read, and for a new
/// computer points `source` at a registry with nothing in it.
fn sample_restore(source: &mut home::Source, dialog: &str, demo: bool) -> Option<PathBuf> {
    let new = matches!(
        dialog,
        "new-computer" | "restore" | "restore-folder" | "restored"
    );
    if !demo || !(new || matches!(dialog, "summary" | "replace")) {
        return None;
    }
    let dir = source.db.parent()?.to_owned();
    let folder = restore::sample_folder(&source.db, &dir).ok()?;
    if new {
        source.db = dir.join("new-computer").join("auden.db");
        source.book = None;
        std::fs::create_dir_all(source.db.parent()?).ok()?;
    }
    Some(folder)
}

fn load_dashboard(source: &home::Source) -> Result<dashboard::Data, String> {
    let today = chrono::Local::now().date_naive();
    dashboard::load(&source.db, source.book.as_deref(), today)
}

impl Shell {
    /// The window's root, the same on the launcher and in a workspace.
    fn root(&self, cx: &mut Context<Self>) -> Div {
        let entered = self.source.book.as_deref().filter(|_| !self.in_launcher);
        let entered = entered.map(|number| {
            let found = self.launcher.read(cx).find(number);
            let name = found.map_or_else(|| number.to_owned(), |b| b.name.clone());
            (name, number.to_owned())
        });
        let copy = self.source.copy.as_ref().map(|date| {
            let line = format!(
                "עותק לבדיקה: שוחזר מגיבוי מ-{}, לא הספר הפעיל",
                kit::ltr(date)
            );
            div()
                .flex_none()
                .w_full()
                .px(px(th::S_16))
                .py(px(th::S_8))
                .bg(kit::tone_fill(kit::Tone::Warn))
                .border_b_1()
                .border_color(kit::tone_color(kit::Tone::Warn))
                .child(kit::fill(kit::strong(t(&line))))
        });
        div()
            .flex()
            .flex_col()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Auden")
            .on_action(cx.listener(|this, run: &kit::Run, window, cx| this.run(run.0, window, cx)))
            .on_action(|_: &kit::FocusNext, window, cx| kit::step_focus(true, window, cx))
            .on_action(|_: &kit::FocusPrev, window, cx| kit::step_focus(false, window, cx))
            .on_action(
                cx.listener(|this, _: &kit::ShowLauncher, _, cx| this.go(Target::Launcher, cx)),
            )
            .on_action(cx.listener(|this, _: &kit::NewDocument, _, cx| this.act("new_invoice", cx)))
            .bg(th::ground())
            .text_color(th::ink())
            .text_size(px(th::FS_14))
            .font_family(th::UI_FONT)
            .font_features(th::tabular())
            .child(title_strip(
                entered.as_ref().map(|(n, b)| (n.as_str(), b.as_str())),
            ))
            .children(copy)
    }

    /// What is under the title strip; dialogs cover it and leave the strip usable.
    fn content() -> Div {
        div()
            .flex()
            .flex_col()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
    }

    fn launcher_screen(&self, cx: &mut Context<Self>) -> Div {
        let (add, body, dialog) = self.launcher.update(cx, |view, cx| {
            let add = (!view.is_empty()).then(|| view.actions(cx).into_any_element());
            (add, view.body(cx), view.dialog(cx))
        });
        let page = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .track_focus(&self.page_focus)
            .child(kit::page_with_header("launcher", brand::header(add), body));
        let page = keyed(page, &self.launcher, Launcher::screen_key, Launcher::escape);
        let page = kit::enter_page("launcher-enter", page, self.forward);
        let help = self.help(cx);
        let restore = self.restore.update(cx, |view, cx| view.dialog(cx));
        self.root(cx).child(
            Self::content()
                .child(page)
                .children(dialog)
                .children(restore)
                .children(help),
        )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(land) = self.restore.update(cx, |view, _| view.take_land()) {
            cx.defer_in(window, move |_, window, cx| window.focus(&land, cx));
        }
        if std::mem::take(&mut self.landing) {
            // Deferred until this frame is drawn: only then are the page's controls known.
            cx.defer_in(window, |_, window, cx| window.focus_next(cx));
        }
        if let Some(gallery) = &self.gallery {
            let gallery = gallery.clone();
            return self.root(cx).child(Self::content().child(gallery));
        }
        if self.in_launcher {
            if !self.restore.read(cx).is_open()
                && let Some(land) = self.launcher.update(cx, |view, cx| view.take_land(cx))
            {
                cx.defer_in(window, move |_, window, cx| window.focus(&land, cx));
            }
            return self.launcher_screen(cx);
        }
        let actions;
        // Pinned under a form, outside what scrolls.
        let mut footer = None;
        let mut scroll_id = self.page.id();
        let body = match self.page {
            Page::Home => {
                actions = self.quick_actions(cx);
                let all = cx.listener(|this, _, _, cx| this.show(Page::Documents, cx));
                let first = cx.listener(|this, _, _, cx| this.act("new_invoice", cx));
                let settings = cx.listener(|this, _, _, cx| this.show(Page::Settings, cx));
                let waiting = cx.listener(|this, _, _, cx| {
                    this.show(Page::Documents, cx);
                    this.documents.update(cx, |view, cx| view.show_pending(cx));
                });
                let missing = cx.listener(|this, _, _, cx| {
                    this.show(Page::Expenses, cx);
                    this.expenses.update(cx, |view, cx| view.show_missing(cx));
                });
                let backup = cx.listener(|this, _, window, cx| {
                    this.arrive(Target::Backup, window, cx);
                    this.backups.update(cx, |view, cx| view.backup(cx));
                });
                let strip = self.backup_warning.as_ref();
                let strip = strip.map(|warning| backup::strip(warning, backup));
                let body = dashboard::body(&self.dashboard, waiting, missing, all, first, settings);
                match strip {
                    Some(strip) => kit::groups().child(strip).child(body),
                    None => body,
                }
            }
            Page::Backup => {
                let (buttons, body) = self
                    .backups
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::Customers => {
                let (buttons, body) = self.customers.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
                    (view.actions(cx), view.body(cx))
                });
                actions = buttons;
                body
            }
            Page::Journal => {
                let (buttons, body) = self.journal.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
                    footer = view.footer(cx);
                    (view.actions(cx), view.body(cx))
                });
                actions = buttons;
                body
            }
            Page::Documents => {
                let (buttons, body) = self.documents.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
                    (view.actions(cx), view.body(cx))
                });
                actions = buttons;
                body
            }
            Page::Receipts => {
                let (buttons, body) = self.receipts.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
                    (view.actions(cx), view.body(cx))
                });
                actions = buttons;
                body
            }
            Page::Expenses => {
                let (buttons, body) = self.expenses.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
                    (view.actions(cx), view.body(cx))
                });
                actions = buttons;
                body
            }
            Page::Deposits => {
                actions = None;
                self.deposits.update(cx, |view, cx| view.body(cx))
            }
            Page::Donations => {
                let (buttons, body) = self
                    .donations
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::SupplierPayment => {
                let (buttons, body) = self
                    .payments
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::CardMatch => {
                let body = self.matching.update(cx, |view, cx| {
                    footer = view.footer(cx);
                    view.body(cx)
                });
                actions = None;
                body
            }
            Page::Bank => {
                actions = None;
                self.bank.update(cx, |view, cx| view.body(cx))
            }
            Page::Reports => {
                actions = None;
                self.reports.update(cx, |view, cx| view.body(cx))
            }
            Page::Ledger => {
                actions = None;
                self.ledger.update(cx, |view, cx| {
                    view.land(window, cx);
                    view.body(cx)
                })
            }
            Page::Sales => {
                let (buttons, body) = self
                    .sales
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::Settings => {
                let (buttons, body) = self
                    .settings
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::Import => {
                let (buttons, body) = self
                    .import
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
        };
        let title = t(self.page.name());
        let subtitle = t(&self.page.subtitle());
        let number = self.source.book.as_deref().unwrap_or_default();
        let business = self.launcher.read(cx).find(number);
        let business = business.map_or_else(|| number.to_owned(), |b| b.name.clone());
        let bar = self.menubar.update(cx, |bar, cx| {
            let (category, here) = (self.page.category(), self.page.command());
            bar.view(&business, category, here, window, cx)
        });
        // While a menu is open, a press on the page only closes it.
        let veil = self.menubar.read(cx).is_open().then(|| {
            let menubar = self.menubar.clone();
            div()
                .id("page-veil")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    menubar.update(cx, |bar, cx| bar.close(cx));
                })
        });
        let land = match self.page {
            Page::Documents => self.documents.update(cx, |view, cx| view.take_land(cx)),
            Page::Receipts => self.receipts.update(cx, |view, _| view.take_land()),
            Page::Deposits => self
                .deposits
                .update(cx, |view, cx| view.take_land(window, cx)),
            Page::Settings => self.settings.update(cx, |view, cx| view.take_land(cx)),
            Page::Bank => {
                self.bank.update(cx, |view, cx| view.take_land(window, cx));
                None
            }
            _ => None,
        };
        if let Some(land) = land {
            // After the landing above, so the form's own box wins.
            cx.defer_in(window, move |_, window, cx| window.focus(&land, cx));
        }
        // These land on the first control of an area of their page.
        let area = match self.page {
            Page::Expenses => self.expenses.update(cx, |view, _| view.take_land()),
            Page::SupplierPayment => self.payments.update(cx, |view, _| view.take_land()),
            Page::Reports => self.reports.update(cx, |view, _| view.take_land()),
            Page::Sales => self.sales.update(cx, |view, _| view.take_land()),
            Page::Import if self.import.update(cx, |view, _| view.take_land()) => {
                Some(self.page_focus.clone())
            }
            _ => None,
        };
        if let Some(area) = area {
            cx.defer_in(window, move |_, window, cx| {
                window.focus(&area, cx);
                window.focus_next(cx);
            });
        }
        // A new id on each page replays the entrance.
        let enter = ("page-enter", self.page as usize);
        let card = div()
            .track_focus(&self.page_focus)
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .map(|d| match self.page {
                // A long form: Save stays in view while it scrolls.
                Page::Settings => {
                    let page =
                        kit::page_with_pinned_title(scroll_id, title, subtitle, actions, body);
                    d.child(kit::enter_page(enter, page, self.forward))
                }
                _ if footer.is_some() => {
                    let page =
                        kit::page_with_pinned_title(scroll_id, title, subtitle, actions, body)
                            .children(footer);
                    d.child(kit::enter_page(enter, page, self.forward))
                }
                _ => {
                    let page = kit::page(scroll_id, title, subtitle, actions, body);
                    d.child(kit::enter_page(enter, page, self.forward))
                }
            })
            .when(self.page == Page::Journal, |d| {
                let journal = self.journal.clone();
                let escape = self.journal.clone();
                d.capture_key_down(move |event, window, cx| {
                    journal.update(cx, |view, cx| view.screen_key(event, window, cx))
                })
                .on_key_down(move |event, _, cx| {
                    escape.update(cx, |view, cx| view.escape(event, cx))
                })
            })
            .when(self.page == Page::Documents, |d| {
                let documents = self.documents.clone();
                let escape = self.documents.clone();
                d.capture_key_down(move |event, window, cx| {
                    documents.update(cx, |view, cx| view.screen_key(event, window, cx))
                })
                .on_key_down(move |event, _, cx| {
                    escape.update(cx, |view, cx| view.escape(event, cx))
                })
            })
            .when(self.page == Page::Receipts, |d| {
                let receipts = self.receipts.clone();
                let escape = self.receipts.clone();
                d.capture_key_down(move |event, window, cx| {
                    receipts.update(cx, |view, cx| view.screen_key(event, window, cx))
                })
                .on_key_down(move |event, _, cx| {
                    escape.update(cx, |view, cx| view.escape(event, cx))
                })
            })
            .map(|d| match self.page {
                Page::Expenses => keyed(d, &self.expenses, Expenses::screen_key, Expenses::escape),
                Page::SupplierPayment => keyed(
                    d,
                    &self.payments,
                    SupplierPayments::screen_key,
                    SupplierPayments::escape,
                ),
                Page::CardMatch => keyed(
                    d,
                    &self.matching,
                    CardMatching::screen_key,
                    CardMatching::escape,
                ),
                Page::Bank => keyed(d, &self.bank, Banking::screen_key, Banking::escape),
                Page::Deposits => keyed(d, &self.deposits, Deposits::screen_key, Deposits::escape),
                Page::Backup => keyed(d, &self.backups, Backups::screen_key, |_, _, _, _| {}),
                Page::Settings => keyed(d, &self.settings, Settings::screen_key, Settings::escape),
                Page::Import => keyed(d, &self.import, Import::screen_key, Import::escape),
                Page::Reports => keyed(d, &self.reports, Reports::screen_key, |_, _, _, _| {}),
                Page::Ledger => keyed(d, &self.ledger, Ledger::screen_key, |_, _, _, _| {}),
                Page::Sales => keyed(d, &self.sales, SalesReports::screen_key, |_, _, _, _| {}),
                _ => d,
            })
            .children(veil);
        let dialog = match self.page {
            Page::Customers => self.customers.update(cx, |view, cx| view.dialog(cx)),
            Page::Journal => self.journal.update(cx, |view, cx| view.dialog(cx)),
            Page::Deposits => self.deposits.update(cx, |view, cx| view.dialog(cx)),
            _ => None,
        };
        let help = self.help(cx);
        let closing = self.close_question(cx);
        let restore = self.restore.update(cx, |view, cx| view.dialog(cx));
        self.root(cx).child(
            Self::content()
                .child(bar)
                .child(card)
                .children(dialog)
                .children(restore)
                .children(help)
                .children(closing),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::keys::press;
    use auden_core::deposit::DepositKind;
    use gpui::{TestAppContext, VisualTestContext};

    fn open<'a>(
        cx: &'a mut TestAppContext,
        dir: &std::path::Path,
        dialog: &'static str,
    ) -> (Entity<Shell>, &'a mut VisualTestContext) {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir, today).unwrap();
        cx.update(kit::bind_keys);
        let (shell, cx) =
            cx.add_window_view(|window, cx| Shell::new(source, "customers", dialog, window, cx));
        cx.run_until_parked();
        (shell, cx)
    }

    fn form_is_open(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
        let customers = shell.read_with(cx, |shell, _| shell.customers.clone());
        customers.update(cx, |view, cx| view.dialog(cx).is_some())
    }

    #[gpui::test]
    fn escape_from_a_form_gives_the_focus_back_to_the_page(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "add");
        press(cx, "escape");
        assert!(!form_is_open(&shell, cx));
        // The page's first control is the button that opens the form.
        press(cx, "enter");
        assert!(form_is_open(&shell, cx));
    }

    #[gpui::test]
    fn a_view_that_replaces_another_takes_the_focus(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let customers = shell.read_with(cx, |shell, _| shell.customers.clone());
        let inside = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let page = &shell.read(cx).page_focus;
                page.contains_focused(window, cx) && !page.is_focused(window)
            })
        };
        // Tab past the category bar onto "add", which the card view removes.
        for _ in 0..16 {
            if inside(cx) {
                break;
            }
            press(cx, "tab");
        }
        assert!(inside(cx));
        customers.update(cx, |view, cx| view.show_first(cx));
        cx.run_until_parked();
        assert!(inside(cx));
    }

    #[gpui::test]
    fn a_page_picked_from_the_category_bar_takes_the_focus(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let menubar = shell.read_with(cx, |shell, _| shell.menubar.clone());
        menubar.update(cx, |_, cx| cx.emit(Target::Documents));
        cx.run_until_parked();
        cx.update(|window, cx| {
            let page = &shell.read(cx).page_focus;
            assert!(page.contains_focused(window, cx) && !page.is_focused(window));
        });
    }

    fn page(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> &'static str {
        shell.read_with(cx, |shell, _| shell.page.id())
    }

    #[gpui::test]
    fn function_and_control_keys_change_the_page(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        for (key, id) in [
            ("ctrl-1", "journal"),
            ("ctrl-2", "documents"),
            ("ctrl-3", "receipts"),
            ("ctrl-4", "expenses"),
            ("ctrl-5", "customers"),
            ("ctrl-6", "reports"),
            ("ctrl-7", "settings"),
            ("ctrl-9", "ledger"),
            ("f9", "deposits"),
            ("ctrl-0", "home"),
            ("f8", "receipts"),
            ("ctrl-f1", "customers"),
            ("f2", "documents"),
            ("ctrl-0", "home"),
            ("f3", "documents"),
        ] {
            press(cx, key);
            cx.run_until_parked();
            assert_eq!(page(&shell, cx), id, "{key}");
        }
        press(cx, "ctrl-b");
        assert!(shell.read_with(cx, |shell, _| shell.in_launcher));
        // No business is entered: there is no page to move to.
        press(cx, "ctrl-1");
        assert!(shell.read_with(cx, |shell, _| shell.in_launcher));
    }

    #[gpui::test]
    fn the_help_opens_and_escape_returns_to_where_it_was(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "add");
        press(cx, "escape");
        let open_now =
            |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.help.is_some());
        for key in ["f1", "?"] {
            press(cx, key);
            assert!(open_now(cx), "{key}");
            // The sheet is a dialog: Tab stays on it and the page under it keeps still.
            press(cx, "tab ctrl-1");
            assert_eq!(page(&shell, cx), "customers");
            press(cx, "escape");
            assert!(!open_now(cx), "{key}");
        }
        // The focus is back on the button that opens the form.
        press(cx, "enter");
        assert!(form_is_open(&shell, cx));
    }

    #[gpui::test]
    fn shortcuts_do_nothing_under_a_form_dialog(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "add");
        // The focus is in the form's first text field.
        press(cx, "ctrl-1 f2 f1 ?");
        cx.run_until_parked();
        assert_eq!(page(&shell, cx), "customers");
        assert!(form_is_open(&shell, cx));
        assert!(shell.read_with(cx, |shell, _| shell.help.is_none()));
    }

    #[gpui::test]
    fn a_question_mark_in_a_text_field_is_not_a_shortcut(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        press(cx, "ctrl-7");
        cx.run_until_parked();
        // The settings page opens on its first field.
        press(cx, "?");
        assert!(shell.read_with(cx, |shell, _| shell.help.is_none()));
        press(cx, "f1");
        assert!(shell.read_with(cx, |shell, _| shell.help.is_some()));
    }

    #[gpui::test]
    fn tab_scrolls_the_focused_control_into_the_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let source = crate::demo::create(dir.path(), today).unwrap();
        cx.update(kit::bind_keys);
        let (_, cx) =
            cx.add_window_view(|window, cx| Shell::new(source, "settings", "", window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(500.)));
        cx.run_until_parked();
        let mut seen = 0;
        for key in ["tab"; 40].into_iter().chain(["shift-tab"; 40]) {
            press(cx, key);
            cx.run_until_parked();
            let Some(at) = kit::keys::focused_bounds(cx) else {
                continue;
            };
            let height = cx.update(|window, _| window.viewport_size().height);
            assert!(
                at.top() >= gpui::px(0.) && at.bottom() <= height,
                "{key}: {at:?}"
            );
            seen += 1;
        }
        assert!(seen > 40);
    }

    #[gpui::test]
    fn a_journal_entry_is_recorded_with_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let journal = shell.read_with(cx, |shell, _| shell.journal.clone());
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let type_in = |cx: &mut VisualTestContext, text: &str| {
            cx.simulate_input(text);
            cx.run_until_parked();
        };
        let status = |cx: &mut VisualTestContext, reference: &str| {
            journal.read_with(cx, |journal, _| journal.listed(reference))
        };
        // An account by its code, then on to the debit box.
        let account = |cx: &mut VisualTestContext, code: &str| {
            keys(cx, "f11");
            type_in(cx, code);
            keys(cx, "enter");
            keys(cx, "enter");
        };

        keys(cx, "ctrl-1");
        // The list opens on the button that starts an entry, and the form on its date.
        keys(cx, "enter");
        // From the date to the reference, past the number, to the description.
        keys(cx, "enter");
        type_in(cx, "7001");
        keys(cx, "enter enter");
        type_in(cx, "keys only");
        keys(cx, "enter");
        account(cx, "5000");
        type_in(cx, "100");
        keys(cx, "enter enter");
        account(cx, "1020");
        keys(cx, "enter");
        type_in(cx, "60");
        // The last box of the last row starts another one.
        keys(cx, "enter");
        account(cx, "1400");
        keys(cx, "enter");
        type_in(cx, "40");
        keys(cx, "ctrl-enter");
        keys(cx, "escape");
        assert_eq!(status(cx, "7001"), Some((false, 10_000)));

        // F12 takes the header from the entry above; Ctrl+S keeps it as a draft.
        keys(cx, "enter");
        keys(cx, "enter");
        type_in(cx, "7002");
        keys(cx, "enter enter f12 enter");
        keys(cx, "f12 enter f12 enter enter");
        account(cx, "1020");
        keys(cx, "enter");
        type_in(cx, "=");
        keys(cx, "ctrl-s");
        // The fresh form holds nothing, so one Escape leaves it.
        keys(cx, "escape");
        assert_eq!(status(cx, "7002"), Some((true, 10_000)));

        // A form with something in it asks twice.
        keys(cx, "enter enter");
        type_in(cx, "7003");
        keys(cx, "escape");
        assert_eq!(journal.read_with(cx, |j, _| j.scroll_id()), "journal-new");
        keys(cx, "escape");
        assert_eq!(journal.read_with(cx, |j, _| j.scroll_id()), "journal");
    }

    #[gpui::test]
    fn an_invoice_and_a_receipt_are_issued_with_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (documents, receipts) = shell.read_with(cx, |shell, _| {
            (shell.documents.clone(), shell.receipts.clone())
        });
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let type_in = |cx: &mut VisualTestContext, text: &str| {
            cx.simulate_input(text);
            cx.run_until_parked();
        };
        let form = |cx: &mut VisualTestContext| documents.read_with(cx, |view, _| view.scroll_id());

        // The form opens on the customer search. Down to the names, back up, Enter picks.
        keys(cx, "f2");
        assert_eq!(form(cx), "document-new");
        keys(cx, "down down up up enter");
        // The focus is on the first line: description, quantity, price.
        type_in(cx, "keys only");
        keys(cx, "enter enter");
        type_in(cx, "123.45");
        // A row opened and left empty is dropped on save.
        keys(cx, "enter ctrl-enter");
        assert_eq!(form(cx), "document");
        keys(cx, "ctrl-2");
        let customer = documents.read_with(cx, |view, _| view.listed(12_345));
        assert!(customer.is_some());

        // A form with something in it asks twice.
        keys(cx, "f2");
        type_in(cx, "a");
        keys(cx, "escape");
        assert_eq!(form(cx), "document-new");
        keys(cx, "escape");
        assert_eq!(form(cx), "documents");

        // The list of receipts opens on the button that starts one.
        keys(cx, "ctrl-3");
        keys(cx, "enter");
        assert_eq!(receipts.read_with(cx, |r, _| r.scroll_id()), "receipt-form");
        keys(cx, "down enter");
        type_in(cx, "77.70");
        keys(cx, "ctrl-enter");
        assert_eq!(receipts.read_with(cx, |r, _| r.scroll_id()), "receipts");
        assert!(receipts.read_with(cx, |r, _| r.listed(7_770)).is_some());

        // Enter on the search picks the first name; an empty form leaves on one Escape.
        keys(cx, "f8");
        keys(cx, "enter");
        keys(cx, "escape");
        assert_eq!(receipts.read_with(cx, |r, _| r.scroll_id()), "receipts");
    }

    #[gpui::test]
    fn the_remaining_screens_work_with_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (expenses, payments, settings, launcher) = shell.read_with(cx, |shell, _| {
            (
                shell.expenses.clone(),
                shell.payments.clone(),
                shell.settings.clone(),
                shell.launcher.clone(),
            )
        });
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let type_in = |cx: &mut VisualTestContext, text: &str| {
            cx.simulate_input(text);
            cx.run_until_parked();
        };
        let form = |cx: &mut VisualTestContext| expenses.read_with(cx, |view, _| view.scroll_id());

        // An untouched expense form leaves on one Escape, a typed one on two.
        let start = |cx: &mut VisualTestContext| {
            shell.update(cx, |shell, cx| shell.act("new_expense", cx));
            cx.run_until_parked();
        };
        start(cx);
        assert_eq!(form(cx), "expenses-new");
        keys(cx, "escape");
        assert_eq!(form(cx), "expenses");
        start(cx);
        // The supplier has the focus, the invoice number is the next stop.
        keys(cx, "tab");
        type_in(cx, "88");
        keys(cx, "escape");
        assert_eq!(form(cx), "expenses-new");
        keys(cx, "escape");
        assert_eq!(form(cx), "expenses");

        // The payment form opens on the supplier; Escape twice empties it.
        shell.update_in(cx, |shell, window, cx| {
            shell.arrive(Target::SupplierPayment, window, cx)
        });
        cx.run_until_parked();
        keys(cx, "tab tab");
        type_in(cx, "150");
        let typed = |cx: &mut VisualTestContext| payments.read_with(cx, |p, cx| p.dirty(cx));
        keys(cx, "escape");
        assert!(typed(cx));
        keys(cx, "escape");
        assert!(!typed(cx));

        // Settings: the VAT box first, Enter goes on without saving, Escape twice reverts.
        keys(cx, "ctrl-7");
        type_in(cx, "1");
        keys(cx, "enter");
        type_in(cx, "x");
        let dirty = |cx: &mut VisualTestContext| settings.read_with(cx, |s, cx| s.dirty(cx));
        assert!(dirty(cx));
        keys(cx, "escape");
        assert!(dirty(cx));
        keys(cx, "escape");
        assert!(!dirty(cx));

        // The launcher opens on the search; Enter enters the first business found.
        keys(cx, "ctrl-b");
        assert!(shell.read_with(cx, |shell, _| shell.in_launcher));
        type_in(cx, "513456780");
        keys(cx, "down up enter");
        assert!(!shell.read_with(cx, |shell, _| shell.in_launcher));
        assert!(launcher.read_with(cx, |l, _| l.find("513456780").is_some()));

        // The arrows move between the rows; Enter opens the one in focus, and Tab reaches its
        // menu.
        let entered = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |shell, _| {
                (!shell.in_launcher).then(|| shell.source.book.clone())
            })
        };
        keys(cx, "ctrl-b");
        keys(cx, "enter");
        let first = entered(cx).expect("the first business");
        keys(cx, "ctrl-b");
        keys(cx, "down down enter");
        let second = entered(cx).expect("the second business");
        assert_ne!(first, second);
        keys(cx, "ctrl-b");
        keys(cx, "down down tab tab enter down escape");
        assert!(entered(cx).is_none());
    }

    #[gpui::test]
    fn rows_are_one_tab_stop_moved_by_arrows_and_opened_by_enter(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        macro_rules! walk {
            ($key:literal, $view:ident) => {{
                press(cx, $key);
                cx.run_until_parked();
                let view = shell.read_with(cx, |shell, _| shell.$view.clone());
                let row = |cx: &mut VisualTestContext| {
                    cx.run_until_parked();
                    cx.update(|window, cx| view.read(cx).row_focus(window))
                };
                let tab_to_row = |cx: &mut VisualTestContext| {
                    for _ in 0..60 {
                        if row(cx).0.is_some() {
                            break;
                        }
                        press(cx, "tab");
                    }
                    row(cx).0.expect($key)
                };
                let first = tab_to_row(cx);
                press(cx, "down");
                let second = row(cx).0.expect($key);
                assert_ne!(second, first, $key);
                press(cx, "up up");
                assert_eq!(row(cx).0, Some(first), $key);
                press(cx, "end");
                let last = row(cx).0.expect($key);
                assert_ne!(last, first, $key);
                press(cx, "down");
                assert_eq!(row(cx).0, Some(last), $key);
                press(cx, "home down");
                assert_eq!(row(cx).0, Some(second), $key);
                // Leaving and coming back lands on the same row: the others are not tab stops.
                press(cx, "shift-tab");
                assert_eq!(row(cx).0, None, $key);
                assert_eq!(tab_to_row(cx), second, $key);
                assert!(!row(cx).1, $key);
                press(cx, "enter");
                assert!(row(cx).1, $key);
            }};
        }
        walk!("ctrl-1", journal);
        walk!("ctrl-2", documents);
        walk!("ctrl-5", customers);
    }

    #[gpui::test]
    fn matches_are_searched_and_confirmed_without_the_mouse(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let db = shell.read_with(cx, |shell, _| shell.source.db.clone());
        let book = crate::reports::open_book(&db, crate::demo::COMPANY).unwrap();
        crate::bank::sample(&book, "ai").unwrap();
        let bank = shell.read_with(cx, |shell, _| shell.bank.clone());
        bank.update(cx, |view, cx| {
            view.open_book(Some(crate::demo::COMPANY.to_owned()), cx)
        });
        press(cx, "ctrl-8");
        cx.run_until_parked();
        let search = bank.read_with(cx, |view, _| view.search());
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| search.read(cx).state(window))
        };
        let tab_to_start = |cx: &mut VisualTestContext| {
            for _ in 0..60 {
                if state(cx).3 == Some("start") {
                    return;
                }
                press(cx, "tab");
            }
            panic!("the search button was not reached");
        };
        let matches = || book.bank_matches().unwrap().len();
        let before = matches();

        // No server is configured: the reason, and what the code found by itself.
        tab_to_start(cx);
        press(cx, "enter");
        assert_eq!(state(cx), ("done", 1, 0, Some("row")));
        press(cx, "escape");
        assert_eq!(state(cx), ("closed", 0, 0, Some("start")));

        // With a provider: the first send of the business shows what would leave.
        search.update(cx, |ai, _| ai.answers = crate::ai_settings::Answers::Picks);
        press(cx, "enter");
        assert_eq!(state(cx).0, "preview");
        press(cx, "enter");
        let (step, proposals, marked, focus) = state(cx);
        assert_eq!((step, marked, focus), ("done", 0, Some("row")));
        assert!(proposals >= 2, "{proposals}");

        press(cx, "space");
        assert_eq!(state(cx).2, 1);
        press(cx, "down space");
        assert_eq!(state(cx).2, 2);
        assert_eq!(matches(), before);
        press(cx, "ctrl-enter");
        assert_eq!(matches(), before + 2);
        assert_eq!(state(cx).1, proposals - 2);
        press(cx, "escape");
        assert_eq!(state(cx).0, "closed");

        // A run: Esc stops it, the next Esc closes.
        let account = book.list_bank_accounts().unwrap()[0].account;
        search.update(cx, |ai, cx| ai.script("ai-running", account, cx));
        let control = search.read_with(cx, |ai, _| ai.running()).expect("a run");
        tab_to_start(cx);
        press(cx, "escape");
        assert!(control.stopped());
        assert_eq!(state(cx).0, "done");
        press(cx, "escape");
        assert_eq!(state(cx).0, "closed");

        // Another business cancels the run and drops what it held.
        search.update(cx, |ai, cx| ai.script("ai-running", account, cx));
        let control = search.read_with(cx, |ai, _| ai.running()).expect("a run");
        bank.update(cx, |view, cx| view.open_book(None, cx));
        assert!(control.stopped());
        assert_eq!(state(cx).0, "closed");
    }

    #[gpui::test]
    fn a_bank_statement_is_matched_without_the_mouse(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let db = shell.read_with(cx, |shell, _| shell.source.db.clone());
        let book = crate::reports::open_book(&db, crate::demo::COMPANY).unwrap();
        crate::bank::sample(&book, "statement").unwrap();
        let bank = shell.read_with(cx, |shell, _| shell.bank.clone());
        bank.update(cx, |view, cx| {
            view.open_book(Some(crate::demo::COMPANY.to_owned()), cx)
        });
        press(cx, "ctrl-8");
        cx.run_until_parked();
        let rows = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| bank.read(cx).row_focus(window))
        };
        let panel = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| bank.read(cx).panel_focus(window, cx))
        };
        let matches = || book.bank_matches().unwrap().len();
        let before = matches();

        // Tab reaches the proposal and Enter approves it; the focus lands on its row.
        for _ in 0..60 {
            if rows(cx)[1].is_some() {
                break;
            }
            press(cx, "tab");
        }
        let proposed = rows(cx)[1].expect("a proposal");
        press(cx, "enter");
        assert_eq!(matches(), before + 1);
        assert_eq!(rows(cx)[0], Some(proposed));

        // Enter on a matched row asks for the reason; Escape goes back to the row.
        press(cx, "enter");
        assert_eq!(panel(cx), (true, Some("reason")));
        press(cx, "escape");
        assert!(!panel(cx).0);
        assert_eq!(rows(cx)[0], Some(proposed));
        press(cx, "enter");
        cx.simulate_input("טעות");
        press(cx, "ctrl-enter");
        assert_eq!(matches(), before);
        assert_eq!(rows(cx)[0], Some(proposed));

        // By hand: the offered line has the focus and Enter matches it.
        press(cx, "enter");
        assert_eq!(rows(cx)[2], Some(0));
        press(cx, "enter");
        assert_eq!(matches(), before + 1);
        assert_eq!(rows(cx)[0], Some(proposed));

        // The fee has no line in the book: its panel leads to an entry from the row.
        press(cx, "end enter");
        assert_eq!(panel(cx), (true, Some("close")));
        press(cx, "tab enter");
        assert_eq!(panel(cx), (true, Some("contra")));
        press(cx, "enter down enter");
        assert_eq!(panel(cx), (true, Some("contra")));
        press(cx, "enter");
        assert_eq!(panel(cx), (true, Some("description")));
        press(cx, "ctrl-enter");
        assert!(!panel(cx).0);
        assert_eq!(matches(), before + 2);
    }

    #[gpui::test]
    fn the_ledger_opens_an_entry_and_comes_back_without_the_mouse(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (ledger, journal) =
            shell.read_with(cx, |shell, _| (shell.ledger.clone(), shell.journal.clone()));
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| ledger.read(cx).state(window))
        };
        let tab_to_row = |cx: &mut VisualTestContext| {
            for _ in 0..60 {
                if state(cx).1.is_some() {
                    break;
                }
                keys(cx, "tab");
            }
            state(cx).1.expect("a row")
        };
        // The demo's entries are dated back from 28/12/2026.
        let dates = |cx: &mut VisualTestContext| {
            ledger.update(cx, |view, cx| view.cover_the_demo(cx));
            cx.run_until_parked();
        };

        keys(cx, "ctrl-9");
        assert_eq!(page(&shell, cx), "ledger");
        dates(cx);
        keys(cx, "f11");
        cx.simulate_input("1020");
        keys(cx, "enter");
        assert_eq!(state(cx).0, Some(1020));
        let first = tab_to_row(cx);
        keys(cx, "down");
        let second = state(cx).1.expect("a second row");
        assert_ne!(first, second);

        keys(cx, "enter");
        assert_eq!(page(&shell, cx), "journal");
        assert_eq!(journal.read_with(cx, |j, _| j.scroll_id()), "journal-entry");
        keys(cx, "escape");
        assert_eq!(page(&shell, cx), "ledger");
        assert_eq!(state(cx), (Some(1020), Some(second)));

        // An entry being typed is kept: the ledger stays where it is.
        keys(cx, "ctrl-1 enter enter");
        cx.simulate_input("7009");
        cx.run_until_parked();
        keys(cx, "ctrl-9");
        tab_to_row(cx);
        keys(cx, "enter");
        assert_eq!(page(&shell, cx), "ledger");
        assert_eq!(journal.read_with(cx, |j, _| j.scroll_id()), "journal-new");
        assert!(cx.update(|_, cx| journal.read(cx).unsaved(cx)));

        // Another business starts with no account.
        keys(cx, "ctrl-b");
        keys(cx, "down enter");
        assert!(!shell.read_with(cx, |shell, _| shell.in_launcher));
        assert_eq!(state(cx).0, None);
    }

    #[gpui::test]
    fn two_cheques_are_deposited_with_the_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (deposits, source) = shell.read_with(cx, |shell, _| {
            (
                shell.deposits.clone(),
                (shell.source.db.clone(), shell.source.book.clone()),
            )
        });
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            deposits.read_with(cx, |view, _| view.state())
        };
        let today = chrono::Local::now().date_naive();
        deposits.update(cx, |view, cx| view.sample(today, cx));
        let book = crate::reports::open_book(&source.0, &source.1.unwrap()).unwrap();

        keys(cx, "f9");
        assert_eq!(page(&shell, cx), "deposits");
        keys(cx, "space down space");
        assert_eq!(state(cx), (2, false));
        keys(cx, "ctrl-enter");
        assert_eq!(state(cx).0, 0);
        let stored = book.list_deposits(today, today).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].total, 358_000);
        let entries = book.list_entries(today, today).unwrap();
        assert!(entries.iter().any(|e| e.reference == "הפקדת צ'קים"));
        // The focus is on the first line that still waits.
        keys(cx, "space");
        assert_eq!(state(cx).0, 1);
        keys(cx, "escape");
        assert_eq!(state(cx).0, 0);
    }

    #[gpui::test]
    fn a_deposit_is_cancelled_and_made_again(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (deposits, source) = shell.read_with(cx, |shell, _| {
            (
                shell.deposits.clone(),
                (shell.source.db.clone(), shell.source.book.clone()),
            )
        });
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let today = chrono::Local::now().date_naive();
        deposits.update(cx, |view, cx| view.sample(today, cx));
        let book = crate::reports::open_book(&source.0, &source.1.unwrap()).unwrap();
        keys(cx, "f9");
        keys(cx, "space ctrl-enter");

        cx.update(|window, cx| {
            deposits.update(cx, |view, cx| view.ask(DepositKind::Cheque, 1, window, cx))
        });
        cx.run_until_parked();
        // The focus is in the reason box.
        cx.simulate_input("טעות");
        keys(cx, "ctrl-enter");
        let cancelled = book.deposit(DepositKind::Cheque, 1).unwrap();
        assert_eq!(cancelled.cancelled_on, Some(today));

        deposits.update(cx, |view, cx| view.redeposit(DepositKind::Cheque, 1, cx));
        cx.run_until_parked();
        assert_eq!(deposits.read_with(cx, |view, _| view.state().0), 1);
        keys(cx, "ctrl-enter");
        let again = book.deposit(DepositKind::Cheque, 2).unwrap();
        assert_eq!(again.total, cancelled.total);
    }

    #[gpui::test]
    fn a_book_without_settings_reaches_a_deposit_from_the_screen(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (deposits, source) = shell.read_with(cx, |shell, _| {
            (
                shell.deposits.clone(),
                (shell.source.db.clone(), shell.source.book.clone()),
            )
        });
        let book = crate::reports::open_book(&source.0, &source.1.unwrap()).unwrap();
        book.save_payment_accounts(&Default::default()).unwrap();
        press(cx, "f9");
        cx.run_until_parked();
        assert!(deposits.read_with(cx, |view, _| view.state().1));
        deposits.update(cx, |view, cx| view.type_bank(["12", "600", "4455"], cx));
        press(cx, "ctrl-enter");
        cx.run_until_parked();
        assert!(!deposits.read_with(cx, |view, _| view.state().1));
        let accounts = book.payment_accounts().unwrap();
        assert!(accounts.cash.is_some() && accounts.cheque.is_some() && accounts.bank.is_some());
        let banks = book.list_bank_accounts().unwrap();
        assert_eq!(Some(banks[0].ledger), accounts.bank);
    }

    #[gpui::test]
    fn a_due_date_is_corrected_with_the_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (deposits, source) = shell.read_with(cx, |shell, _| {
            (
                shell.deposits.clone(),
                (shell.source.db.clone(), shell.source.book.clone()),
            )
        });
        let keys = |cx: &mut VisualTestContext, keys: &'static str| {
            press(cx, keys);
            cx.run_until_parked();
        };
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            deposits.read_with(cx, |view, cx| view.cheque_state(cx))
        };
        let today = chrono::Local::now().date_naive();
        deposits.update(cx, |view, cx| view.sample(today, cx));
        let book = crate::reports::open_book(&source.0, &source.1.unwrap()).unwrap();
        let go = |cx: &mut VisualTestContext| {
            shell.update(cx, |shell, cx| {
                shell.go(Target::Deposits(crate::deposits::Tab::Cheques), cx)
            });
            cx.run_until_parked();
        };

        go(cx);
        // The overdue cheques lead the list.
        assert_eq!(state(cx).0[..2], [50_101, 50_102]);
        keys(cx, "down enter");
        assert_eq!(state(cx).1, Some(false));
        keys(cx, "escape");
        assert_eq!(state(cx).1, None);
        // The focus is back on the row that was open.
        keys(cx, "enter");
        let later = today + chrono::Days::new(40);
        cx.simulate_input(&crate::documents::day(later));
        keys(cx, "enter");
        assert_eq!(state(cx).1, None);
        let audit = book.cheque_audit_log().unwrap();
        assert_eq!((audit[0].number, audit[0].new_due), (50_102, later));
        assert_eq!(state(cx).0.last(), Some(&50_102));

        // A deposited cheque is warned about.
        keys(cx, "f9");
        keys(cx, "space ctrl-enter");
        go(cx);
        deposits.update(cx, |view, cx| view.list_every_state(cx));
        cx.run_until_parked();
        keys(cx, "home enter");
        assert_eq!(state(cx).1, Some(true));
    }

    fn auto_backups(dir: &std::path::Path) -> usize {
        let Ok(found) = std::fs::read_dir(dir.join("backups")) else {
            return 0;
        };
        let names = found.map(|entry| entry.unwrap().file_name());
        names
            .filter(|name| name.to_string_lossy().contains("_auto"))
            .count()
    }

    fn closed(cx: &mut VisualTestContext) -> bool {
        cx.run_until_parked();
        cx.cx.windows().is_empty()
    }

    #[gpui::test]
    fn closing_a_changed_book_writes_a_backup(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (_, cx) = open(cx, dir.path(), "");
        assert!(!cx.simulate_close());
        assert!(closed(cx));
        assert_eq!(auto_backups(dir.path()), 1);
    }

    #[gpui::test]
    fn closing_an_unchanged_book_writes_none(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let source = shell.read_with(cx, |shell, _| {
            (shell.source.db.clone(), shell.source.book.clone().unwrap())
        });
        backup::run(&source.0, &source.1, |db, number| db.backup_now(number)).unwrap();
        cx.simulate_close();
        assert!(closed(cx));
        assert_eq!(auto_backups(dir.path()), 0);
    }

    #[gpui::test]
    fn a_failed_backup_asks_before_closing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        std::fs::write(dir.path().join("backups"), "").unwrap();
        assert!(!cx.simulate_close());
        assert!(!closed(cx));
        let asked =
            |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.closing.clone());
        assert!(matches!(asked(cx), Some(Closing::Failed(_))));
        // The focus starts on staying.
        press(cx, "enter");
        assert_eq!(asked(cx), None);
    }

    #[gpui::test]
    fn the_backup_page_works_from_the_menu_with_keys(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let menubar = shell.read_with(cx, |shell, _| shell.menubar.clone());
        menubar.update(cx, |_, cx| cx.emit(Target::Backup));
        cx.run_until_parked();
        assert_eq!(page(&shell, cx), "backup");
        press(cx, "ctrl-enter");
        cx.run_until_parked();
        let written = std::fs::read_dir(dir.path().join("backups")).unwrap();
        assert_eq!(written.count(), 1);
        // Past the restore button to the list's one tab stop; Enter asks about that file.
        press(cx, "tab tab");
        press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(restore_step(&shell, cx), "summary");
        press(cx, "escape");
        assert_eq!(restore_step(&shell, cx), "closed");
    }

    fn restore_step(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> &'static str {
        cx.run_until_parked();
        let restore = shell.read_with(cx, |shell, _| shell.restore.clone());
        restore.read_with(cx, |view, _| view.step_name())
    }

    /// A shell on the launcher of an empty registry, with a folder of three businesses' backups.
    fn new_computer<'a>(
        cx: &'a mut TestAppContext,
        dir: &std::path::Path,
    ) -> (Entity<Shell>, &'a mut VisualTestContext, PathBuf) {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let mut source = crate::demo::create(dir, today).unwrap();
        let folder = restore::sample_folder(&source.db, dir).unwrap();
        source.db = dir.join("new").join("auden.db");
        source.book = None;
        std::fs::create_dir_all(dir.join("new")).unwrap();
        cx.update(kit::bind_keys);
        let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(source, "", "", window, cx));
        cx.run_until_parked();
        (shell, cx, folder)
    }

    fn answer(shell: &Entity<Shell>, cx: &mut VisualTestContext, path: PathBuf) {
        let restore = shell.read_with(cx, |shell, _| shell.restore.clone());
        restore.update(cx, |view, _| view.answer = Some(path));
    }

    fn businesses(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> usize {
        let launcher = shell.read_with(cx, |shell, _| shell.launcher.clone());
        launcher.read_with(cx, |view, _| view.taken().len())
    }

    #[gpui::test]
    fn an_empty_registry_is_rebuilt_from_a_folder_with_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx, folder) = new_computer(cx, dir.path());
        answer(&shell, cx, folder);
        assert_eq!(businesses(&shell, cx), 0);
        // From "add the first business" to "restore".
        press(cx, "tab enter");
        assert_eq!(restore_step(&shell, cx), "pick");
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "folder");
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "done");
        assert_eq!(businesses(&shell, cx), 3);
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "closed");
    }

    #[gpui::test]
    fn one_file_adds_its_business_with_keys_only(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx, folder) = new_computer(cx, dir.path());
        let file = std::fs::read_dir(folder).unwrap().next().unwrap().unwrap();
        answer(&shell, cx, file.path());
        press(cx, "tab enter");
        // Past the folder button to the file one.
        press(cx, "tab enter");
        assert_eq!(restore_step(&shell, cx), "summary");
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "done");
        assert_eq!(businesses(&shell, cx), 1);
    }

    #[gpui::test]
    fn enter_alone_never_replaces_a_book(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (db, number) = shell.read_with(cx, |shell, _| {
            (shell.source.db.clone(), shell.source.book.clone().unwrap())
        });
        let taken = backup::run(&db, &number, |db, number| db.backup_now(number)).unwrap();
        let customers = || {
            let book = crate::reports::open_book(&db, &number).unwrap();
            book.list_customers().unwrap().len()
        };
        let before = customers();
        let book = crate::reports::open_book(&db, &number).unwrap();
        let mut added = book.list_customers().unwrap()[0].customer.clone();
        added.name = "נוסף אחרי הגיבוי".to_owned();
        added.tax_id = None;
        book.add_customer(&added).unwrap();

        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let restore = shell.read_with(cx, |shell, _| shell.restore.clone());
        let seen = opened.clone();
        restore.update(cx, |view, cx| {
            view.set_spawn(std::rc::Rc::new(move |command| {
                let args = command.get_args().map(|a| a.to_string_lossy().into_owned());
                seen.borrow_mut().push(args.collect::<Vec<_>>());
                Ok(())
            }));
            view.open_file(&number, taken.file.clone(), cx);
        });
        assert_eq!(restore_step(&shell, cx), "summary");

        // The first button opens a copy.
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "done");
        assert_eq!(customers(), before + 1);
        let args = opened.borrow()[0].clone();
        let copy = home::Source::parse(args, |_| None).unwrap();
        assert!(copy.copy.is_some() && copy.db != db);
        assert_eq!(copy.book.as_deref(), Some(number.as_str()));
        assert!(copy.db.exists());
        std::fs::remove_dir_all(copy.db.parent().unwrap()).unwrap();

        restore.update(cx, |view, cx| {
            view.open_file(&number, taken.file.clone(), cx)
        });
        assert_eq!(restore_step(&shell, cx), "summary");
        // Past the first button to "replace": it only asks.
        press(cx, "tab enter");
        assert_eq!(restore_step(&shell, cx), "replace");
        // Enter on the button that has the focus goes back.
        press(cx, "enter");
        assert_eq!(restore_step(&shell, cx), "summary");
        assert_eq!(customers(), before + 1);
    }

    #[gpui::test]
    fn a_book_is_replaced_after_its_number_is_typed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (db, number) = shell.read_with(cx, |shell, _| {
            (shell.source.db.clone(), shell.source.book.clone().unwrap())
        });
        let taken = backup::run(&db, &number, |db, number| db.backup_now(number)).unwrap();
        let book = crate::reports::open_book(&db, &number).unwrap();
        let before = book.list_customers().unwrap().len();
        let mut added = book.list_customers().unwrap()[0].customer.clone();
        added.name = "נוסף אחרי הגיבוי".to_owned();
        added.tax_id = None;
        book.add_customer(&added).unwrap();
        let restore = shell.read_with(cx, |shell, _| shell.restore.clone());
        restore.update(cx, |view, cx| {
            view.open_file(&number, taken.file.clone(), cx)
        });
        assert_eq!(restore_step(&shell, cx), "summary");
        // Cancel, then the first row's button.
        press(cx, "tab enter");
        assert_eq!(restore_step(&shell, cx), "replace");
        // The disabled button is no stop: from Cancel to the number box.
        press(cx, "tab");
        cx.simulate_input(&number);
        cx.run_until_parked();
        press(cx, "shift-tab enter");
        assert_eq!(restore_step(&shell, cx), "done");
        assert_eq!(book.list_customers().unwrap().len(), before);
    }

    #[gpui::test]
    fn the_home_screen_warns_after_a_week_without_a_backup(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = open(cx, dir.path(), "");
        let (db, number) = shell.read_with(cx, |shell, _| {
            (shell.source.db.clone(), shell.source.book.clone().unwrap())
        });
        let written = backup::run(&db, &number, |db, number| db.backup_now(number)).unwrap();
        let old = format!("2025-01-01_090000_{number}.auden-backup");
        std::fs::rename(written.file, dir.path().join("backups").join(old)).unwrap();
        let warned = |cx: &mut VisualTestContext| {
            shell.update(cx, |shell, cx| {
                shell.show(Page::Home, cx);
                shell.backup_warning.clone()
            })
        };
        // The same book as the old file holds: nothing to lose.
        assert_eq!(warned(cx), None);
        backup::run(&db, &number, |db, number| {
            let book = db.open_book(number)?;
            let mut setup = book.setup()?;
            setup.profile.header.phone = "09-7654321".to_owned();
            book.save_setup(&setup)
        })
        .unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2025, 1, 1);
        assert_eq!(warned(cx), Some(BackupWarning::Old(day)));
    }
}
