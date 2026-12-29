//! The window's frame: the launcher of all businesses, or one business's workspace with the
//! category bar across the top and the page under it.

use crate::brand;
use crate::customers::Customers;
use crate::dashboard;
use crate::documents::Documents;
use crate::expenses::Expenses;
use crate::home;
use crate::kit::{self, t};
use crate::launcher::{self, Launcher};
use crate::menubar::{Menubar, Target};
use crate::receipts::Receipts;
use crate::reports::Reports;
use crate::sales_reports::SalesReports;
use crate::settings::Settings;
use crate::supplier_payments::SupplierPayments;
use crate::theme as th;
use gpui::{AnyElement, Context, Div, Entity, FocusHandle, Window, div, prelude::*, px};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Customers,
    Documents,
    Receipts,
    Expenses,
    SupplierPayment,
    Reports,
    Sales,
    Settings,
}

impl Page {
    const ALL: [Page; 9] = [
        Page::Home,
        Page::Customers,
        Page::Documents,
        Page::Receipts,
        Page::Expenses,
        Page::SupplierPayment,
        Page::Sales,
        Page::Reports,
        Page::Settings,
    ];

    fn name(self) -> &'static str {
        match self {
            Page::Home => "בית",
            Page::Customers => "לקוחות",
            Page::Documents => "מסמכים",
            Page::Receipts => "קבלות",
            Page::Expenses => "חשבוניות הוצאה",
            Page::SupplierPayment => "תשלום לספק",
            Page::Reports => "דוחות",
            Page::Sales => "דוחות מכירות",
            Page::Settings => "הגדרות",
        }
    }

    /// Scroll position is kept per page under this id, and `AUDEN_PAGE` names it.
    fn id(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Customers => "customers",
            Page::Documents => "documents",
            Page::Receipts => "receipts",
            Page::Expenses => "expenses",
            Page::SupplierPayment => "supplier-payment",
            Page::Reports => "reports",
            Page::Sales => "sales",
            Page::Settings => "settings",
        }
    }
}

pub struct Shell {
    /// On the launcher no business is entered and there is no category bar.
    in_launcher: bool,
    page: Page,
    dashboard: Result<dashboard::Data, String>,
    source: home::Source,
    launcher: Entity<Launcher>,
    customers: Entity<Customers>,
    documents: Entity<Documents>,
    receipts: Entity<Receipts>,
    expenses: Entity<Expenses>,
    payments: Entity<SupplierPayments>,
    reports: Entity<Reports>,
    sales: Entity<SalesReports>,
    settings: Entity<Settings>,
    menubar: Entity<Menubar>,
    focus: FocusHandle,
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
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let page = Page::ALL.into_iter().find(|p| p.id() == page);
        let in_launcher = page.is_none() || source.book.is_none();
        let page = page.unwrap_or(Page::Home);
        let launcher = cx.new(|cx| Launcher::new(source.db.clone(), cx));
        cx.observe(&launcher, |_, _, cx| cx.notify()).detach();
        let customers = cx.new(|cx| Customers::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&customers, |_, _, cx| cx.notify()).detach();
        let documents = cx.new(|cx| Documents::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&documents, |_, _, cx| cx.notify()).detach();
        let receipts = cx.new(|_| Receipts::new(source.db.clone(), source.book.clone()));
        cx.observe(&receipts, |_, _, cx| cx.notify()).detach();
        let expenses = cx.new(|cx| Expenses::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&expenses, |_, _, cx| cx.notify()).detach();
        let payments =
            cx.new(|cx| SupplierPayments::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&payments, |_, _, cx| cx.notify()).detach();
        let reports = cx.new(|cx| Reports::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&reports, |_, _, cx| cx.notify()).detach();
        let sales = cx.new(|cx| SalesReports::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&sales, |_, _, cx| cx.notify()).detach();
        let settings = cx.new(|cx| Settings::new(source.db.clone(), source.book.clone(), cx));
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let menubar = cx.new(Menubar::new);
        cx.observe(&menubar, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&menubar, window, |this, _, &target, window, cx| {
            // The category that had the focus is done; Tab starts over from the window.
            window.focus(&this.focus, cx);
            this.go(target, cx);
        })
        .detach();
        cx.subscribe(&launcher, |this, _, event, cx| {
            if let launcher::Event::Selected(number) = event {
                kit::close_menu();
                this.in_launcher = false;
                this.source.book = Some(number.clone());
                this.page = Page::Home;
                this.customers
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.documents
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.receipts
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.expenses
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.payments
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.reports
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.sales
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
                this.settings
                    .update(cx, |view, cx| view.open_book(Some(number.clone()), cx));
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
        if in_launcher && matches!(dialog, "menu" | "edit" | "delete") {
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
                _ => {}
            });
        }
        if !in_launcher && page == Page::Expenses {
            expenses.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Reports {
            reports.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Sales {
            sales.update(cx, |view, cx| view.script(dialog, cx));
        }
        if !in_launcher && page == Page::Settings {
            settings.update(cx, |view, cx| view.script(dialog, cx));
        }
        let dashboard = load_dashboard(&source);
        Shell {
            in_launcher,
            page,
            dashboard,
            source,
            launcher,
            customers,
            documents,
            receipts,
            expenses,
            payments,
            reports,
            sales,
            settings,
            menubar,
            focus,
        }
    }

    /// Show `page` with what is stored now.
    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        kit::close_menu();
        self.page = page;
        match page {
            Page::Home => self.dashboard = load_dashboard(&self.source),
            Page::Customers => self.customers.update(cx, |view, cx| view.visit(cx)),
            Page::Documents => self.documents.update(cx, |view, cx| view.visit(cx)),
            Page::Receipts => self.receipts.update(cx, |view, cx| view.visit(cx)),
            Page::Expenses => self.expenses.update(cx, |view, cx| view.visit(cx)),
            Page::SupplierPayment => self.payments.update(cx, |view, cx| view.visit(cx)),
            Page::Reports => self.reports.update(cx, |view, cx| view.visit(cx)),
            Page::Sales => self.sales.update(cx, |view, cx| view.visit(cx)),
            Page::Settings => self.settings.update(cx, |view, cx| view.visit(cx)),
        }
        cx.notify();
    }

    /// Follow a command of the category bar.
    fn go(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Home => self.show(Page::Home, cx),
            Target::Launcher => {
                kit::close_menu();
                self.in_launcher = true;
                self.launcher.update(cx, |view, cx| view.visit(cx));
                cx.notify();
            }
            Target::Customers => self.show(Page::Customers, cx),
            Target::Documents => self.show(Page::Documents, cx),
            Target::NewDocument(kind) => {
                self.show(Page::Documents, cx);
                self.documents
                    .update(cx, |view, cx| view.start_new_of(kind, cx));
            }
            Target::Receipts => self.show(Page::Receipts, cx),
            Target::Expenses => self.show(Page::Expenses, cx),
            Target::SupplierPayment => self.show(Page::SupplierPayment, cx),
            Target::Report(slug) => {
                self.show(Page::Reports, cx);
                self.reports.update(cx, |view, cx| view.script(slug, cx));
            }
            Target::Sales(view_slug) => {
                self.show(Page::Sales, cx);
                self.sales.update(cx, |view, cx| view.script(view_slug, cx));
            }
            Target::Settings => self.show(Page::Settings, cx),
        }
    }

    /// The dashboard's quick actions: each opens its page on a new form.
    fn quick_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Without a book there is nothing to write into.
        self.dashboard.as_ref().ok()?;
        let invoice = kit::button("home-invoice", t("חשבונית חדשה"), kit::Variant::Primary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = Page::Documents;
                this.documents.update(cx, |view, cx| {
                    view.visit(cx);
                    view.start_new(cx);
                });
                cx.notify();
            }));
        let receipt = kit::button("home-receipt", t("קבלה חדשה"), kit::Variant::Standard).on_click(
            cx.listener(|this, _, _, cx| {
                this.page = Page::Receipts;
                this.receipts.update(cx, |view, cx| {
                    view.visit(cx);
                    view.start_new(cx);
                });
                cx.notify();
            }),
        );
        let buttons = kit::row().gap(px(th::S_8)).child(invoice).child(receipt);
        Some(buttons.into_any_element())
    }
}

fn load_dashboard(source: &home::Source) -> Result<dashboard::Data, String> {
    let today = chrono::Local::now().date_naive();
    dashboard::load(&source.db, source.book.as_deref(), today)
}

impl Shell {
    /// The window's root, the same on the launcher and in a workspace.
    fn root(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_action(|_: &kit::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &kit::FocusPrev, window, cx| window.focus_prev(cx))
            .bg(th::frame())
            .text_color(th::ink())
            .text_size(px(th::FS_14))
            .font_family(th::UI_FONT)
    }

    fn launcher_screen(&self, cx: &mut Context<Self>) -> Div {
        let (add, body, dialog) = self.launcher.update(cx, |view, cx| {
            let add = (!view.is_empty()).then(|| view.add_button(cx).into_any_element());
            (add, view.body(cx), view.dialog(cx))
        });
        let page = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .bg(th::ground())
            .child(kit::page_with_header("launcher", brand::header(add), body));
        self.root().child(page).children(dialog)
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.in_launcher {
            return self.launcher_screen(cx);
        }
        let actions;
        let mut scroll_id = self.page.id();
        let body = match self.page {
            Page::Home => {
                actions = self.quick_actions(cx);
                dashboard::body(&self.dashboard)
            }
            Page::Customers => {
                let (buttons, body) = self.customers.update(cx, |view, cx| {
                    scroll_id = view.scroll_id();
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
            Page::SupplierPayment => {
                let (buttons, body) = self
                    .payments
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
            }
            Page::Reports => {
                let (buttons, body) = self
                    .reports
                    .update(cx, |view, cx| (view.actions(cx), view.body(cx)));
                actions = buttons;
                body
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
        };
        let title = t(self.page.name());
        let number = self.source.book.as_deref().unwrap_or_default();
        let business = self.launcher.read(cx).find(number);
        let business = business.map_or_else(|| number.to_owned(), |b| b.name.clone());
        let bar = self
            .menubar
            .update(cx, |bar, cx| bar.view(&business, window, cx));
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
        let card = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .bg(th::ground())
            .border_t_1()
            .border_color(th::line())
            .map(|d| match self.page {
                // A long form: Save stays in view while it scrolls.
                Page::Settings => {
                    d.child(kit::page_with_pinned_title(scroll_id, title, actions, body))
                }
                _ => d.child(kit::page(scroll_id, title, actions, body)),
            })
            .children(veil);
        let dialog = match self.page {
            Page::Customers => self.customers.update(cx, |view, cx| view.dialog(cx)),
            _ => None,
        };
        self.root().child(bar).child(card).children(dialog)
    }
}
