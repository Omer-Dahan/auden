//! The `auden settings` subcommands. They work on the book selected with `--book`.

use std::path::Path;

use auden_core::journal::parse_date;
use auden_core::money::format_agorot;
use auden_store::{
    BankAccount, BookDb, BusinessDb, ChequeSeries, CodeList, HomeLayout, HomePreset, HomeSection,
    InstitutionKind, OptionScreen, SettingCode, SettingList, StoreError,
};
use chrono::{Local, NaiveDate};
use clap::{Args, Subcommand, ValueEnum};

use crate::HELP_TEMPLATE;
use crate::account::SortCodeArgs;
use crate::doctype::DocTypeCommand;
use crate::journal::CliError;

const OPTIONS_TEMPLATE: &str = "{about}\n\nשימוש: {usage}\n\nאפשרויות:\n{options}";

#[derive(Subcommand)]
pub enum SettingsCommand {
    /// הצגת הגדרות הספר
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> settings show"
    )]
    Show,
    /// עדכון הגדרות הספר
    #[command(
        help_template = OPTIONS_TEMPLATE,
        override_usage = "auden --book <מספר עסק> settings set [אפשרויות]"
    )]
    Set(SetArgs),
    /// מוסד ציבורי ותרומות: סוג המוסד, תיק פקיד שומה ואישור סעיף 46
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Institution(InstitutionCommand),
    /// מסך הבית: כרטיסי הנתונים והפעולות המהירות
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Home(HomeCommand),
    /// רשימות קודים: מע"מ, סטטוס, כרטיס, דוחות, מאזן וקופה
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Code(CodeCommand),
    /// קודי מיון
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    SortCode(SortCodeCommand),
    /// הגדרות סוגי המסמכים
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Doctype(DocTypeCommand),
    /// מספרי שיקים לפי חשבון בנק
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Cheques(ChequesCommand),
    /// הגדרות הדפסה וסריקה: paper, copies, scan-folder
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Print(OptionCommand),
    /// דוא"ל וחתימה דיגיטלית: sender, smtp-host, smtp-port, smtp-user, certificate
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    Mail(OptionCommand),
    /// חשבוניות ישראל, הזדהות ואיפוס: client-id, user-id
    #[command(subcommand, help_template = HELP_TEMPLATE)]
    IsraelInvoices(InvoicesCommand),
}

#[derive(Subcommand)]
pub enum InstitutionCommand {
    /// הצגת פרטי המוסד ותוקף האישור
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
    /// עדכון פרטי המוסד ותוקף האישור
    #[command(help_template = OPTIONS_TEMPLATE)]
    Set(InstitutionArgs),
}

#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct InstitutionArgs {
    /// סוג המוסד: association, public-company, trust, או none לעסק שאינו מוסד
    #[arg(long, value_name = "סוג")]
    kind: Option<KindArg>,
    /// מספר תיק המוסד אצל פקיד השומה
    #[arg(long, value_name = "מספר")]
    tax_file: Option<String>,
    /// תחילת תוקף אישור סעיף 46 (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    section46_from: Option<String>,
    /// היום האחרון של אישור סעיף 46 (YYYY-MM-DD)
    #[arg(long, value_name = "תאריך")]
    section46_until: Option<String>,
    /// קוד חשבון ההכנסות מתרומות
    #[arg(long, value_name = "קוד")]
    income_account: Option<u32>,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Association,
    PublicCompany,
    Trust,
    None,
}

impl From<KindArg> for Option<InstitutionKind> {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Association => Some(InstitutionKind::Association),
            KindArg::PublicCompany => Some(InstitutionKind::PublicCompany),
            KindArg::Trust => Some(InstitutionKind::Trust),
            KindArg::None => None,
        }
    }
}

#[derive(Subcommand)]
pub enum HomeCommand {
    /// הצגת פריסת מסך הבית
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
    /// עדכון פריסת מסך הבית
    #[command(help_template = OPTIONS_TEMPLATE)]
    Set(HomeArgs),
}

#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct HomeArgs {
    /// פריסה מוכנה: accountant או business. שינויים נוספים חלים עליה
    #[arg(long, value_name = "פריסה")]
    preset: Option<PresetName>,
    /// כרטיס בתבנית מזהה:on|off, ואפשר להוסיף :מקום
    #[arg(long, value_name = "כרטיס")]
    card: Vec<String>,
    /// פעולה מהירה בתבנית מזהה:on|off, ואפשר להוסיף :מקום
    #[arg(long, value_name = "פעולה")]
    action: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum PresetName {
    /// רואה חשבון
    Accountant,
    /// בעל עסק
    Business,
}

impl From<PresetName> for HomePreset {
    fn from(preset: PresetName) -> Self {
        match preset {
            PresetName::Accountant => Self::Accountant,
            PresetName::Business => Self::Business,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ListName {
    /// קודי מע"מ
    VatCode,
    /// קודי סטטוס עסק
    BusinessStatus,
    /// קודי סוג כרטיס
    CardType,
    /// קבוצות לדוחות הכספיים
    ReportGroup,
    /// סעיפים לדוחות הכספיים
    ReportSection,
    /// סווגי מאזן
    BalanceClass,
    /// סוגי קבלה
    ReceiptType,
    /// סוגי הפקדה
    DepositType,
    /// קודי בנק
    Bank,
    /// סוגי תקבול
    PaymentType,
}

impl From<ListName> for SettingList {
    fn from(list: ListName) -> Self {
        match list {
            ListName::VatCode => Self::VatCode,
            ListName::BusinessStatus => Self::BusinessStatus,
            ListName::CardType => Self::CardType,
            ListName::ReportGroup => Self::ReportGroup,
            ListName::ReportSection => Self::ReportSection,
            ListName::BalanceClass => Self::BalanceClass,
            ListName::ReceiptType => Self::Register(CodeList::ReceiptType),
            ListName::DepositType => Self::Register(CodeList::DepositType),
            ListName::Bank => Self::Register(CodeList::Bank),
            ListName::PaymentType => Self::Register(CodeList::PaymentType),
        }
    }
}

#[derive(Args)]
pub struct CodeArgs {
    /// רשימה
    #[arg(value_name = "רשימה")]
    list: ListName,
    /// מספר הקוד
    #[arg(value_name = "קוד")]
    code: u32,
    /// שם
    #[arg(value_name = "שם")]
    name: String,
    /// קבוצה, בסעיפים לדוחות בלבד
    #[arg(long, value_name = "קוד")]
    group: Option<u32>,
}

impl CodeArgs {
    fn split(self) -> (SettingList, SettingCode) {
        let row = SettingCode {
            code: self.code,
            name: self.name,
            group: self.group,
        };
        (self.list.into(), row)
    }
}

#[derive(Subcommand)]
pub enum CodeCommand {
    /// הוספת קוד
    #[command(help_template = OPTIONS_TEMPLATE)]
    Add(CodeArgs),
    /// עדכון קוד קיים
    #[command(help_template = OPTIONS_TEMPLATE)]
    Update(CodeArgs),
    /// הצגת רשימה
    #[command(help_template = OPTIONS_TEMPLATE)]
    List {
        /// רשימה
        #[arg(value_name = "רשימה")]
        list: ListName,
    },
}

#[derive(Subcommand)]
pub enum SortCodeCommand {
    /// הוספת קוד מיון
    #[command(help_template = OPTIONS_TEMPLATE)]
    Add(SortCodeArgs),
    /// עדכון קוד מיון קיים
    #[command(help_template = OPTIONS_TEMPLATE)]
    Update(SortCodeArgs),
    /// רשימת קודי המיון
    #[command(help_template = OPTIONS_TEMPLATE)]
    List,
}

#[derive(Args)]
pub struct ChequeArgs {
    /// קוד בנק
    #[arg(long, value_name = "בנק")]
    bank: u32,
    /// סניף
    #[arg(long, value_name = "סניף")]
    branch: u32,
    /// מספר חשבון
    #[arg(long, value_name = "חשבון")]
    account: u32,
    /// מספר השיק הבא
    #[arg(long, value_name = "מספר")]
    next: u32,
}

impl From<ChequeArgs> for ChequeSeries {
    fn from(args: ChequeArgs) -> Self {
        Self {
            account: BankAccount {
                bank: args.bank,
                branch: args.branch,
                number: args.account,
            },
            next: args.next,
        }
    }
}

#[derive(Subcommand)]
pub enum ChequesCommand {
    /// הגדרת מספר שיק לחשבון בנק
    #[command(help_template = OPTIONS_TEMPLATE)]
    Add(ChequeArgs),
    /// עדכון מספר השיק הבא
    #[command(help_template = OPTIONS_TEMPLATE)]
    Update(ChequeArgs),
    /// רשימת מספרי השיקים
    #[command(help_template = OPTIONS_TEMPLATE)]
    List,
}

#[derive(Args)]
pub struct OptionArgs {
    /// הגדרה וערכה, לדוגמה copies=2
    #[arg(value_name = "הגדרה=ערך", required = true)]
    values: Vec<String>,
}

#[derive(Subcommand)]
pub enum OptionCommand {
    /// עדכון הגדרות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Set(OptionArgs),
    /// הצגת ההגדרות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
}

#[derive(Subcommand)]
pub enum InvoicesCommand {
    /// עדכון פרטי ההזדהות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Set(OptionArgs),
    /// הצגת פרטי ההזדהות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Show,
    /// איפוס פרטי ההזדהות
    #[command(help_template = OPTIONS_TEMPLATE)]
    Reset,
}

#[derive(Args)]
pub struct SetArgs {
    /// שיעור מע"מ באחוזים, 0 עד 99
    #[arg(long, value_name = "אחוז")]
    vat_rate: Option<String>,
    /// חודש תחילת שנת המס, 1 עד 12
    #[arg(long, value_name = "חודש")]
    fiscal_start_month: Option<u32>,
    /// שם העסק להדפסה
    #[arg(long, value_name = "שם")]
    print_name: Option<String>,
    /// מספר העסק להדפסה
    #[arg(long, value_name = "מספר")]
    print_number: Option<String>,
    /// כתובת להדפסה
    #[arg(long, value_name = "כתובת")]
    print_address: Option<String>,
    /// טלפון להדפסה
    #[arg(long, value_name = "טלפון")]
    print_phone: Option<String>,
    /// דוא"ל להדפסה
    #[arg(long, value_name = "דואל")]
    print_email: Option<String>,
    /// קוד חשבון לניכוי מס במקור מלקוחות
    #[arg(long, value_name = "קוד")]
    withholding_receivable: Option<u32>,
    /// קוד חשבון לניכוי מס במקור מספקים
    #[arg(long, value_name = "קוד")]
    withholding_payable: Option<u32>,
}

pub fn run(command: SettingsCommand, db_path: &Path, business: &str) -> Result<(), CliError> {
    let number = business.parse().map_err(StoreError::from)?;
    let book = BusinessDb::open(db_path)?.open_book(&number)?;
    match command {
        SettingsCommand::Show => show(&book),
        SettingsCommand::Set(args) => {
            set(&book, args)?;
            show(&book)
        }
        SettingsCommand::Institution(command) => institution(&book, command),
        SettingsCommand::Home(command) => home(&book, command),
        SettingsCommand::Code(command) => codes(&book, command),
        SettingsCommand::SortCode(command) => sort_codes(&book, command),
        SettingsCommand::Doctype(command) => crate::doctype::run(command, db_path, business),
        SettingsCommand::Cheques(command) => cheques(&book, command),
        SettingsCommand::Print(command) => options(&book, OptionScreen::Print, command),
        SettingsCommand::Mail(command) => options(&book, OptionScreen::Mail, command),
        SettingsCommand::IsraelInvoices(command) => {
            let screen = OptionScreen::IsraelInvoices;
            match command {
                InvoicesCommand::Set(args) => options(&book, screen, OptionCommand::Set(args)),
                InvoicesCommand::Show => options(&book, screen, OptionCommand::Show),
                InvoicesCommand::Reset => {
                    book.reset_options(screen)?;
                    println!("פרטי ההזדהות אופסו");
                    Ok(())
                }
            }
        }
    }
}

fn institution(book: &BookDb, command: InstitutionCommand) -> Result<(), CliError> {
    if let InstitutionCommand::Set(args) = command {
        let mut institution = book.institution()?;
        if let Some(kind) = args.kind {
            institution.kind = kind.into();
        }
        if let Some(tax_file) = args.tax_file {
            institution.tax_file = tax_file;
        }
        if let Some(text) = &args.section46_from {
            institution.section46_from = Some(parse_date(text)?);
        }
        if let Some(text) = &args.section46_until {
            institution.section46_until = Some(parse_date(text)?);
        }
        institution.donation_income_account =
            args.income_account.or(institution.donation_income_account);
        book.save_institution(&institution)?;
    }
    let institution = book.institution()?;
    let date = |day: Option<NaiveDate>| day.map_or("-".to_owned(), |d| d.to_string());
    let account = institution
        .donation_income_account
        .map_or("לא הוגדר".to_owned(), |code| code.to_string());
    println!(
        "סוג המוסד: {}",
        institution.kind.map_or("לא מוסד", InstitutionKind::label)
    );
    println!("תיק פקיד שומה: {}", institution.tax_file);
    println!("חשבון הכנסות מתרומות: {account}");
    println!("אישור סעיף 46 מתאריך: {}", date(institution.section46_from));
    println!(
        "אישור סעיף 46 עד תאריך: {}",
        date(institution.section46_until)
    );
    let today = Local::now().date_naive();
    println!("מצב האישור: {}", institution.approval_on(today).describe());
    Ok(())
}

fn home(book: &BookDb, command: HomeCommand) -> Result<(), CliError> {
    if let HomeCommand::Set(args) = command {
        let mut layout = match args.preset {
            Some(preset) => HomeLayout::preset(preset.into()),
            None => book.home_layout()?,
        };
        for (section, values) in [
            (HomeSection::Card, &args.card),
            (HomeSection::Action, &args.action),
        ] {
            let mut seen = Vec::new();
            for text in values {
                let (id, enabled, position) =
                    parse_home_item(text).ok_or_else(|| CliError::HomeItem(text.clone()))?;
                if seen.contains(&id) {
                    return Err(StoreError::RepeatedHomeId(section, id.to_owned()).into());
                }
                seen.push(id);
                layout.change(section, id, enabled, position)?;
            }
        }
        book.save_home_layout(&layout)?;
    }
    let layout = book.home_layout()?;
    for (title, items) in [
        ("כרטיסים", &layout.cards),
        ("פעולות מהירות", &layout.actions),
    ] {
        println!("{title}");
        for (position, item) in (1..).zip(items) {
            let state = if item.enabled { "on" } else { "off" };
            println!("{position} | {} | {state}", item.id);
        }
    }
    Ok(())
}

/// Reads `id:on|off[:position]`.
fn parse_home_item(text: &str) -> Option<(&str, bool, Option<usize>)> {
    let mut parts = text.split(':');
    let id = parts.next()?;
    let enabled = match parts.next()? {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    let position = match parts.next() {
        Some(number) => Some(number.parse().ok()?),
        None => None,
    };
    parts.next().is_none().then_some((id, enabled, position))
}

fn codes(book: &BookDb, command: CodeCommand) -> Result<(), CliError> {
    match command {
        CodeCommand::Add(args) => {
            let (list, row) = args.split();
            book.add_setting_code(list, &row)?;
            println!("קוד {} נוסף", row.code);
        }
        CodeCommand::Update(args) => {
            let (list, row) = args.split();
            book.update_setting_code(list, &row)?;
            println!("קוד {} עודכן", row.code);
        }
        CodeCommand::List { list } => {
            let list = SettingList::from(list);
            println!("{}", list.label());
            for row in book.setting_codes(list)? {
                let group = row
                    .group
                    .map_or_else(String::new, |code| format!(" | קבוצה {code}"));
                println!("{} | {}{group}", row.code, row.name);
            }
        }
    }
    Ok(())
}

fn sort_codes(book: &BookDb, command: SortCodeCommand) -> Result<(), CliError> {
    match command {
        SortCodeCommand::Add(args) => {
            let row = args
                .into_sort_code(book.vat_rate()?)
                .map_err(StoreError::from)?;
            book.add_sort_code(&row)?;
            println!("קוד המיון {} נוסף", row.code);
        }
        SortCodeCommand::Update(args) => {
            let row = args
                .into_sort_code(book.vat_rate()?)
                .map_err(StoreError::from)?;
            book.update_sort_code(&row)?;
            println!("קוד המיון {} עודכן", row.code);
        }
        SortCodeCommand::List => {
            for row in book.list_sort_codes()? {
                println!(
                    "{} | {} | {} | {}%",
                    row.code,
                    row.name,
                    row.class.label(),
                    format_agorot(row.vat_rate.into())
                );
            }
        }
    }
    Ok(())
}

fn cheques(book: &BookDb, command: ChequesCommand) -> Result<(), CliError> {
    match command {
        ChequesCommand::Add(args) => {
            book.add_cheque_series(args.into())?;
            println!("מספר השיק נשמר");
        }
        ChequesCommand::Update(args) => {
            book.update_cheque_series(args.into())?;
            println!("מספר השיק עודכן");
        }
        ChequesCommand::List => {
            println!("בנק | סניף | חשבון | השיק הבא");
            for row in book.cheque_series()? {
                let account = row.account;
                println!(
                    "{} | {} | {} | {}",
                    account.bank, account.branch, account.number, row.next
                );
            }
        }
    }
    Ok(())
}

fn options(book: &BookDb, screen: OptionScreen, command: OptionCommand) -> Result<(), CliError> {
    if let OptionCommand::Set(args) = command {
        let values: Vec<_> = args
            .values
            .iter()
            .map(|text| text.split_once('=').unwrap_or((text, "")))
            .collect();
        book.save_options(screen, &values)?;
    }
    for &(key, label) in screen.keys() {
        let value = book.option(screen, key)?;
        println!("{key} ({label}): {}", value.as_deref().unwrap_or("-"));
    }
    Ok(())
}

fn set(book: &BookDb, args: SetArgs) -> Result<(), CliError> {
    let mut setup = book.setup()?;
    if let Some(text) = &args.vat_rate {
        setup.settings.vat_rate = crate::doc::parse_rate(text)?;
    }
    if let Some(month) = args.fiscal_start_month {
        setup.profile.fiscal_start_month = month;
    }
    let header = &mut setup.profile.header;
    for (field, value) in [
        (&mut header.name, args.print_name),
        (&mut header.number, args.print_number),
        (&mut header.address, args.print_address),
        (&mut header.phone, args.print_phone),
        (&mut header.email, args.print_email),
    ] {
        if let Some(value) = value {
            *field = value;
        }
    }
    let withholding = &mut setup.withholding;
    withholding.receivable = args.withholding_receivable.or(withholding.receivable);
    withholding.payable = args.withholding_payable.or(withholding.payable);
    book.save_setup(&setup)?;
    Ok(())
}

fn show(book: &BookDb) -> Result<(), CliError> {
    let profile = book.profile()?;
    let header = &profile.header;
    println!(
        "שיעור מע\"מ: {}%",
        format_agorot(book.settings()?.vat_rate.into())
    );
    println!("חודש תחילת שנת המס: {}", profile.fiscal_start_month);
    println!("שם להדפסה: {}", header.name);
    println!("מספר להדפסה: {}", header.number);
    println!("כתובת: {}", header.address);
    println!("טלפון: {}", header.phone);
    println!("דוא\"ל: {}", header.email);
    let withholding = book.withholding_accounts()?;
    let code = |account: Option<u32>| account.map_or("-".to_owned(), |code| code.to_string());
    println!(
        "חשבון ניכוי במקור מלקוחות: {}",
        code(withholding.receivable)
    );
    println!("חשבון ניכוי במקור מספקים: {}", code(withholding.payable));
    Ok(())
}
