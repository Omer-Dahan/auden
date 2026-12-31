//! `AUDEN_DEMO=1`: a throwaway registry and book with sample data, to look at and photograph.

use std::error::Error;
use std::path::Path;

use auden_core::account::{Account, AccountType, Side};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer};
use auden_core::document::{DocumentContent, DocumentKind, DocumentLine};
use auden_core::item::Item;
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_core::receipt::{Cheque, Payment, PaymentMethod, ReceiptContent};
use auden_core::vat::{SortCode, VatClass};
use auden_store::{
    BookDb, BookSettings, BusinessDb, CodeList, DonationContent, ExpenseAccounts, Institution,
    InstitutionKind, PaymentAccounts,
};
use chrono::{Datelike, Days, NaiveDate};

use crate::home::Source;
use crate::import::{SAMPLE_FOLDER, SAMPLE_JOURNAL, SAMPLE_TABLE};

const NUMBER: &str = "513456780";
const RECEIVABLE: u32 = 1100;
const VAT: u32 = 2400;
const INCOME: u32 = 4000;
const CASH: u32 = 1000;
const CHEQUES: u32 = 1010;
const BANK: u32 = 1020;
const PAYABLE: u32 = 2100;
const INPUT_VAT: u32 = 1400;
const MATERIALS: u32 = 5000;
const UTILITIES: u32 = 5100;
const CARDS: u32 = 1030;
const SALES_SORT: u32 = 100;
const OUTSIDE_SORT: u32 = 900;

/// The demo's second business, a company, which opens with an empty book.
pub const COMPANY: &str = "515327120";

/// Creates the sample files in `dir`: two businesses, the first with three customers, a second
/// supplier, the expense accounts, two unpaid proformas, one unpaid tax invoice
/// and journal entries written by hand.
pub fn create(dir: &Path, today: NaiveDate) -> Result<Source, Box<dyn Error>> {
    let db = dir.join("auden.db");
    let registry = BusinessDb::open(&db)?;
    let number: BusinessNumber = NUMBER.parse()?;
    let kind = BusinessType::Licensed;
    registry.add_business(&Business {
        name: "נגרות אלון".to_owned(),
        number: number.clone(),
        kind,
        address: "התעשייה 4, חולון".to_owned(),
        phone: "03-5550100".to_owned(),
        email: String::new(),
        start_year: Some(2019),
        active: true,
        vat_status: kind.default_vat_status(),
    })?;
    let kind = BusinessType::Company;
    registry.add_business(&Business {
        name: "לוי ייעוץ בע\"מ".to_owned(),
        number: COMPANY.parse()?,
        kind,
        address: "דרך מנחם בגין 132, תל אביב".to_owned(),
        phone: String::new(),
        email: String::new(),
        start_year: Some(2022),
        active: true,
        vat_status: kind.default_vat_status(),
    })?;
    let book = registry.open_book(&number)?;
    // `AUDEN_DEMO_EMPTY=1`: the same book with nothing in it, to look at the empty states.
    if std::env::var("AUDEN_DEMO_EMPTY").is_ok_and(|v| v == "1") {
        sample_sources(dir)?;
        return Ok(Source {
            db,
            book: Some(NUMBER.to_owned()),
            data_dir: None,
            copy: None,
        });
    }
    let customer = book.add_customer(&Customer {
        name: "משרד אדריכלים ברק".to_owned(),
        kind: CardKind::Customer,
        tax_id: None,
        address: String::new(),
        city: "תל אביב".to_owned(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 30,
        withholding: Default::default(),
        active: true,
        vat_dealer: None,
    })?;
    book.add_customer(&Customer {
        name: "קפה הגינה".to_owned(),
        kind: CardKind::Customer,
        tax_id: Some("514280957".parse()?),
        address: "הרצל 12".to_owned(),
        city: "ראשון לציון".to_owned(),
        contact: "דנה כהן".to_owned(),
        phone: "03-5550142".to_owned(),
        email: "office@ginacafe.example".to_owned(),
        payment_days: 45,
        withholding: "5".parse()?,
        active: true,
        vat_dealer: None,
    })?;
    book.add_customer(&Customer {
        name: "עצים ופרזול הדרום".to_owned(),
        kind: CardKind::Supplier,
        tax_id: None,
        address: String::new(),
        city: "באר שבע".to_owned(),
        contact: String::new(),
        phone: "08-5550177".to_owned(),
        email: String::new(),
        payment_days: 60,
        withholding: Default::default(),
        active: false,
        vat_dealer: None,
    })?;
    book.add_customer(&Customer {
        name: "פלדות הצפון".to_owned(),
        kind: CardKind::Supplier,
        tax_id: None,
        address: String::new(),
        city: "חיפה".to_owned(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 30,
        withholding: Default::default(),
        active: true,
        vat_dealer: None,
    })?;
    // The accounts a tax invoice and an expense invoice are posted to.
    for (code, name, class, vat_rate) in [
        (SALES_SORT, "מכירות חייבות", VatClass::TaxableSales, 1800),
        (OUTSIDE_SORT, "לא בדוח", VatClass::Outside, 0),
    ] {
        book.add_sort_code(&SortCode {
            code,
            name: name.to_owned(),
            class,
            vat_rate,
        })?;
    }
    for (code, name, side, kind) in [
        (RECEIVABLE, "לקוחות", Side::Debit, AccountType::Asset),
        (VAT, "מע\"מ עסקאות", Side::Credit, AccountType::Liability),
        (INCOME, "הכנסות", Side::Credit, AccountType::Income),
        (CASH, "קופה", Side::Debit, AccountType::Asset),
        (CHEQUES, "צ'קים לפרעון", Side::Debit, AccountType::Asset),
        (BANK, "בנק", Side::Debit, AccountType::Asset),
        (CARDS, "סליקת אשראי", Side::Debit, AccountType::Asset),
        (PAYABLE, "ספקים", Side::Credit, AccountType::Liability),
        (INPUT_VAT, "מע\"מ תשומות", Side::Debit, AccountType::Asset),
        (MATERIALS, "חומרי גלם", Side::Debit, AccountType::Expense),
        (UTILITIES, "חשמל ומים", Side::Debit, AccountType::Expense),
    ] {
        book.add_account(&Account {
            code,
            name: name.to_owned(),
            side,
            kind,
            sort_code: Some(if code == INCOME {
                SALES_SORT
            } else {
                OUTSIDE_SORT
            }),
            vat_code: None,
            report_section: match kind {
                AccountType::Income => "4",
                AccountType::Liability => "2",
                AccountType::Expense => "5",
                _ => "1",
            }
            .to_owned(),
        })?;
    }
    book.save_settings(&BookSettings {
        receivable_account: Some(RECEIVABLE),
        vat_account: Some(VAT),
        income_account: Some(INCOME),
        ..book.settings()?
    })?;
    book.save_payment_accounts(&PaymentAccounts {
        cash: Some(CASH),
        cheque: Some(CHEQUES),
        bank: Some(BANK),
        card: Some(CARDS),
    })?;
    book.save_expense_accounts(&ExpenseAccounts {
        payable: Some(PAYABLE),
        input_vat: Some(INPUT_VAT),
    })?;
    for (number, name, price) in [(1, "כיסא מרופד", 45_000), (2, "שולחן ישיבות", 512_000)]
    {
        book.add_item(&Item {
            number,
            name: name.to_owned(),
            part_number: String::new(),
            unit: "יחידה".to_owned(),
            cost: 0,
            price,
            vat_code: None,
            group: None,
            active: true,
        })?;
    }
    let line = |description: &str, quantity, unit_price| DocumentLine {
        project: None,
        item: None,
        description: description.to_owned(),
        quantity,
        unit_price,
        sort_code: None,
    };
    for (days_ago, kind, lines) in [
        (
            40,
            DocumentKind::Proforma,
            vec![line("ארון קיר מאלון", 1_000, 840_000)],
        ),
        (
            18,
            DocumentKind::TaxInvoice,
            vec![
                line("שולחן ישיבות", 1_000, 512_000),
                line("כיסא מרופד", 8_000, 45_000),
                line("שעות התקנה", 2_500, 22_000),
            ],
        ),
        (
            3,
            DocumentKind::Proforma,
            vec![line("מדפים לארכיון", 1_000, 96_000)],
        ),
    ] {
        book.add_issued(&DocumentContent {
            kind,
            date: today - Days::new(days_ago),
            due: None,
            customer,
            notes: String::new(),
            lines,
        })?;
    }
    sample_entries(&book, today)?;
    sample_sources(dir)?;
    Ok(Source {
        db,
        book: Some(NUMBER.to_owned()),
        data_dir: None,
        copy: None,
    })
}

/// A tax invoice to a dealer and a supplier invoice, both above the threshold and without an
/// allocation number.
#[cfg(test)]
pub fn waiting(db: &Path, business: &str, today: NaiveDate) -> Result<(), Box<dyn Error>> {
    use auden_core::expense::{ExpenseContent, ExpenseLine, ExpenseTarget};

    let book = BusinessDb::open(db)?.open_book(&business.parse()?)?;
    let card = |name: &str, kind, tax_id: &str| -> Result<i64, Box<dyn Error>> {
        Ok(book.add_customer(&Customer {
            name: name.to_owned(),
            kind,
            tax_id: Some(tax_id.parse()?),
            address: String::new(),
            city: "חולון".to_owned(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 30,
            withholding: Default::default(),
            active: true,
            vat_dealer: Some(true),
        })?)
    };
    book.add_issued(&DocumentContent {
        kind: DocumentKind::TaxInvoice,
        date: today,
        due: None,
        customer: card("אולמי הדקל", CardKind::Customer, "512345679")?,
        notes: String::new(),
        lines: vec![DocumentLine {
            project: None,
            item: None,
            description: "ריהוט לאולם".to_owned(),
            quantity: 1_000,
            unit_price: 4_800_000,
            sort_code: None,
        }],
    })?;
    book.add_expense_invoice(&ExpenseContent {
        supplier: card("נסרי אלון", CardKind::Supplier, "514000009")?,
        supplier_number: "5521".to_owned(),
        date: today,
        due: None,
        scan_path: None,
        lines: vec![ExpenseLine {
            target: ExpenseTarget::Account(MATERIALS),
            description: "לוחות אלון".to_owned(),
            amount: 3_200_000,
            vat_rate: 1800,
            vat: 576_000,
        }],
    })?;
    Ok(())
}

/// A two-line entry, one with two accounts on each side, and a draft. None of them touches the
/// income or VAT accounts, so the dashboard figures are those of the documents.
fn sample_entries(book: &BookDb, today: NaiveDate) -> Result<(), Box<dyn Error>> {
    let line = |account, side, amount| JournalLine {
        account,
        side,
        amount,
        project: None,
    };
    let (debit, credit) = (Side::Debit, Side::Credit);
    for (days_ago, reference, description, status, lines) in [
        (
            6,
            "8841",
            "חשבון חשמל",
            EntryStatus::Open,
            vec![line(UTILITIES, debit, 64_250), line(BANK, credit, 64_250)],
        ),
        (
            2,
            "8842",
            "קניות לנגרייה ומים",
            EntryStatus::Open,
            vec![
                line(MATERIALS, debit, 250_000),
                line(UTILITIES, debit, 64_250),
                line(BANK, credit, 200_000),
                line(CASH, credit, 114_250),
            ],
        ),
        (
            1,
            "8843",
            "דבק ואביזרים",
            EntryStatus::Draft,
            vec![line(MATERIALS, debit, 18_600), line(CASH, credit, 18_600)],
        ),
    ] {
        book.post_entry(&JournalEntry {
            date: today - Days::new(days_ago),
            reference: reference.to_owned(),
            number: 1,
            description: description.to_owned(),
            status,
            lines,
        })?;
    }
    Ok(())
}

/// What the import screen is photographed with: a table of cards and a small uniform export.
fn sample_sources(dir: &Path) -> std::io::Result<()> {
    std::fs::write(
        dir.join(SAMPLE_TABLE),
        "\u{FEFF}מספר כרטיס,שם,עיר,טלפון,דוא\"ל,ימי אשראי,ת\"ז,טלפון נוסף,הערות\r\n\
         101,משתלת הגליל,כרמיאל,04-5550111,office@galil.example,30,,054-5550111,לקוח ותיק\r\n\
         102,סטודיו רימון,ירושלים,02-5550123,,45,,,\r\n\
         103,מאפיית השחר,נתניה,09-5550190,shahar@bakery.example,30,,,\r\n\
         104,קפה הגינה,ראשון לציון,03-5550142,,45,514280957,,\r\n\
         105,מוסך הכרמל,חיפה,04-5550172,,30,123456789,,\r\n\
         106,ספריית דעת,רחובות,08-5550135,,30,,,\r\n",
    )?;
    let journal = format!(
        "\u{FEFF}תאריך,חשבון חובה,חשבון זכות,סכום,אסמכתא,פרטים\r\n\
         04/01/2026,{RECEIVABLE},{INCOME},11800.00,501,מכירה בהקפה\r\n\
         18/01/2026,{BANK},{RECEIVABLE},11800.00,502,תקבול מלקוח\r\n\
         02/02/2026,{UTILITIES},{BANK},642.50,503,חשבון חשמל\r\n\
         15/02/2026,{MATERIALS},{PAYABLE},3920.00,504,רכישת עץ אלון\r\n"
    );
    std::fs::write(dir.join(SAMPLE_JOURNAL), journal)?;
    let folder = dir.join(SAMPLE_FOLDER);
    std::fs::create_dir(&folder)?;
    let (ini, data) = uniform_sample();
    std::fs::write(folder.join("INI.TXT"), ini)?;
    std::fs::write(folder.join("BKMVDATA.TXT"), data)
}

/// A fixed width record with each value at its 1 based position.
fn record(length: usize, code: &str, fields: &[(usize, &str)]) -> Vec<char> {
    let mut chars = vec![' '; length];
    for &(start, value) in [(1, code)].iter().chain(fields) {
        for (offset, c) in value.chars().enumerate() {
            chars[start - 1 + offset] = c;
        }
    }
    chars
}

/// `INI.TXT` and `BKMVDATA.TXT` of a business with three accounts and no movements.
fn uniform_sample() -> (String, String) {
    const PRIMARY: &str = "000000000012345";
    const SYSTEM: &str = "&OF1.31&";
    let zero = "+00000000000000";
    let account = |key: &str, name: &str| {
        let sums = [(278, zero), (293, zero), (308, zero)];
        let fields = [(23, key), (38, name)];
        record(376, "B110", &[&fields[..], &sums[..]].concat())
    };
    let mut body = vec![
        record(95, "A100", &[(23, PRIMARY), (38, SYSTEM)]),
        account("1100", "לקוחות"),
        account("2400", "מע\"מ עסקאות"),
        account("8000", "הכנסות ממכירות"),
    ];
    let total = format!("{:015}", body.len() + 1);
    body.push(record(
        110,
        "Z900",
        &[(23, PRIMARY), (38, SYSTEM), (46, &total)],
    ));
    let mut ini = vec![record(
        466,
        "A000",
        &[
            (10, &total),
            (25, NUMBER),
            (34, PRIMARY),
            (49, SYSTEM),
            (215, "נגרות אלון"),
            (363, "2026"),
        ],
    )];
    for code in ["C100", "D110", "D120", "B100", "B110", "M100"] {
        let count = body
            .iter()
            .filter(|line| line.iter().collect::<String>().starts_with(code))
            .count();
        ini.push(record(19, code, &[(5, &format!("{count:015}"))]));
    }
    // Every data record carries its line number and the dealer number.
    for (index, line) in body.iter_mut().enumerate() {
        line.splice(4..13, format!("{:09}", index + 1).chars());
        line.splice(13..22, NUMBER.chars());
    }
    let text = |lines: Vec<Vec<char>>| {
        lines
            .into_iter()
            .map(|line| line.into_iter().collect::<String>() + "\r\n")
            .collect()
    };
    (text(ini), text(body))
}

/// A public institution with two donors and their donations of this year, for the donor
/// summary: a reported receipt, one that still waits, a cheque that falls due next year and a
/// donation without section 46.
pub fn donations(db: &Path, business: &str) -> Result<(), Box<dyn Error>> {
    const DONATIONS: u32 = 4100;
    let book = BusinessDb::open(db)?.open_book(&business.parse()?)?;
    let today = chrono::Local::now().date_naive();
    let day = |month, day| NaiveDate::from_ymd_opt(today.year(), month, day).unwrap_or(today);
    book.add_account(&Account {
        code: DONATIONS,
        name: "תרומות".to_owned(),
        side: Side::Credit,
        kind: AccountType::Income,
        sort_code: Some(OUTSIDE_SORT),
        vat_code: None,
        report_section: "4".to_owned(),
    })?;
    book.save_institution(&Institution {
        kind: Some(InstitutionKind::Association),
        tax_file: "935000017".to_owned(),
        section46_from: None,
        section46_until: today.checked_add_days(Days::new(200)),
        donation_income_account: Some(DONATIONS),
    })?;
    crate::donation_settings::ensure_receipt_types(&book)?;
    let types = book.register_codes(CodeList::ReceiptType)?;
    let of = |approved: bool| {
        let found = types
            .iter()
            .find(|c| (c.section46, c.donation) == (approved, !approved));
        found.map(|c| c.code).unwrap_or_default()
    };
    let donor = |name: &str, id: &str| -> Result<i64, Box<dyn Error>> {
        Ok(book.add_customer(&Customer {
            name: name.to_owned(),
            kind: CardKind::Customer,
            tax_id: Some(id.parse()?),
            address: String::new(),
            city: "חולון".to_owned(),
            contact: String::new(),
            phone: String::new(),
            email: String::new(),
            payment_days: 0,
            withholding: Default::default(),
            active: true,
            vat_dealer: None,
        })?)
    };
    let michal = donor("מיכל אברהם", "123456782")?;
    let yosef = donor("יוסף מזרחי", "000000018")?;
    let cheque = |due| {
        PaymentMethod::Cheque(Cheque {
            bank: 12,
            branch: 600,
            number: 1001,
            due,
        })
    };
    let next_year = NaiveDate::from_ymd_opt(today.year().saturating_add(1), 1, 15).unwrap_or(today);
    for (customer, date, method, amount, approved, report) in [
        (
            michal,
            day(2, 8),
            PaymentMethod::BankTransfer,
            120_000,
            true,
            Some("20480115"),
        ),
        (michal, day(6, 17), PaymentMethod::Cash, 36_000, true, None),
        (michal, day(9, 2), cheque(next_year), 50_000, true, None),
        (
            yosef,
            day(3, 30),
            PaymentMethod::CreditCard,
            18_000,
            true,
            Some("20519402"),
        ),
        (yosef, day(11, 5), PaymentMethod::Cash, 10_000, false, None),
    ] {
        let receipts = book.add_donation(&DonationContent {
            receipt: ReceiptContent {
                date,
                customer,
                notes: String::new(),
                payments: vec![Payment { method, amount }],
            },
            receipt_type: of(approved),
            identity: None,
            purpose: String::new(),
        })?;
        if let (Some(number), Some(receipt)) = (report, receipts.first()) {
            book.set_report_number(receipt.number, number)?;
        }
    }
    Ok(())
}
