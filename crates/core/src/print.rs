//! The printed form of a document: what goes on the page, already worded and formatted, and its
//! HTML. The PDF is drawn from the same page, so both show the same text.

use std::fmt::Write;

use chrono::NaiveDate;

use crate::document::{DocumentContent, DocumentError, DocumentTotals, format_quantity};
use crate::money::format_ils;
use crate::receipt::{PaymentMethod, ReceiptContent};
use crate::tax_allocation::PrintGate;

/// Whether this printout is the original, a copy of it, or a draft that is neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Original,
    Copy,
    Draft,
    /// A letter that only informs, which is no document of the books.
    Letter,
}

impl Mark {
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "מקור",
            Self::Copy => "העתק",
            Self::Draft => "טיוטה",
            Self::Letter => "לידיעה",
        }
    }

    /// For file names.
    pub fn code(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Copy => "copy",
            Self::Draft => "draft",
            Self::Letter => "letter",
        }
    }
}

/// The business as printed at the top of the page. Empty fields are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seller {
    pub name: String,
    /// What the number is, such as `עוסק מורשה` or `ח.פ`.
    pub number_label: String,
    pub number: String,
    pub address: String,
    pub phone: String,
    pub email: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipient {
    pub name: String,
    /// Customer card number.
    pub number: i64,
    /// ת"ז, עוסק or ח.פ, empty when unknown.
    pub tax_id: String,
    pub address: String,
}

/// The wording the income tax rules require of an institution with a section 46 approval.
const SECTION46_STATEMENT: &str = "למוסד אישור מס הכנסה לענין תרומות לפי סעיף 46 לפקודה";

/// Printed on the donor summary, so that it is not taken for a receipt.
pub const NOT_A_RECEIPT: &str = "ריכוז לידיעה, אינו קבלה";

/// Printed on a copy of an invoice that still waits for its allocation number.
const NO_ALLOCATION_YET: &str = "טרם התקבל מספר הקצאה";

/// What stands before the nine digits of an allocation number.
const ALLOCATION_LABEL: &str = "מספר הקצאה: ";

/// Says under an allocation number who gave it.
const ALLOCATION_SOURCE: &str = "מרשות המסים";

/// The numbers reported to the Tax Authority for a donor who has no Israeli ID number.
const NO_ID_NUMBER: &str = "999999999";
const FOREIGN_NUMBER: &str = "888888888";

/// The donor, as frozen on the donation receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DonorId {
    Person(String),
    Company(String),
    Foreign,
    NoId,
    Anonymous,
}

/// What a donation receipt prints on top of what every receipt does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Donation {
    pub donor: DonorId,
    /// Whether a section 46 approval covers the receipt.
    pub approved: bool,
    /// The number the Tax Authority gave for the report of this receipt.
    pub report_number: Option<String>,
    /// The institution's file number at the tax assessor.
    pub tax_file: String,
    pub purpose: String,
}

/// A document that a receipt closes, wholly or in part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    /// The type and number, such as `חשבונית מס מספר 12`.
    pub document: String,
    /// What this receipt paid on it.
    pub paid: i64,
    /// What was still due on it after this receipt.
    pub balance: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    pub title: &'static str,
    /// Share of the table width, in percent.
    pub width: u8,
    /// Numbers and amounts, which read left to right.
    pub numeric: bool,
}

const fn column(title: &'static str, width: u8, numeric: bool) -> Column {
    Column {
        title,
        width,
        numeric,
    }
}

const LINE_COLUMNS: &[Column] = &[
    column("תיאור", 46, false),
    column("כמות", 12, true),
    column("מחיר ליחידה", 21, true),
    column("סה\"כ שורה", 21, true),
];

const PAYMENT_COLUMNS: &[Column] = &[
    column("אמצעי תשלום", 24, false),
    column("פרטים", 55, false),
    column("סכום", 21, true),
];

const SUMMARY_COLUMNS: &[Column] = &[
    column("קבלה", 13, true),
    column("תאריך", 15, true),
    column("אמצעי תשלום", 24, false),
    column("מספר דיווח", 20, false),
    column("סעיף 46", 10, false),
    column("סכום", 18, true),
];

/// One printable page of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintPage {
    pub seller: Seller,
    /// The type and number, such as `חשבונית מס מספר 12`.
    pub title: String,
    pub mark: Mark,
    pub date: NaiveDate,
    pub cancelled: bool,
    pub recipient: Recipient,
    pub columns: &'static [Column],
    pub rows: Vec<Vec<String>>,
    /// Label and amount. The last one is the amount of the document.
    pub totals: Vec<(String, String)>,
    pub notes: String,
    pub donation: Option<Donation>,
    /// What the money of a receipt was received for. Empty for other pages.
    pub settlement: Vec<String>,
    /// The allocation number of an invoice, or what stands in its place.
    pub allocation: Option<String>,
}

/// What every kind of printout has, whatever its table holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub seller: Seller,
    pub recipient: Recipient,
    pub mark: Mark,
    pub cancelled: bool,
}

pub fn day(date: NaiveDate) -> String {
    date.format("%d/%m/%Y").to_string()
}

/// Basis points as a percentage, for example `17%`.
fn percent(basis_points: u32) -> String {
    let text = format!("{}.{:02}", basis_points / 100, basis_points % 100);
    format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
}

fn vat_totals(totals: DocumentTotals, vat_rate: Option<u32>) -> Vec<(String, String)> {
    let vat = match vat_rate {
        Some(rate) => format!("מע\"מ {}", percent(rate)),
        None => "מע\"מ".to_owned(),
    };
    vec![
        ("סכום לפני מע\"מ".to_owned(), format_ils(totals.subtotal)),
        (vat, format_ils(totals.vat)),
        ("סה\"כ".to_owned(), format_ils(totals.total)),
    ]
}

impl PrintPage {
    fn new(
        heading: Heading,
        title: String,
        date: NaiveDate,
        columns: &'static [Column],
        rows: Vec<Vec<String>>,
        totals: Vec<(String, String)>,
        notes: &str,
    ) -> Self {
        Self {
            seller: heading.seller,
            recipient: heading.recipient,
            mark: heading.mark,
            cancelled: heading.cancelled,
            title,
            date,
            columns,
            rows,
            totals,
            notes: notes.trim().to_owned(),
            donation: None,
            settlement: Vec::new(),
            allocation: None,
        }
    }

    /// Applies the allocation gate of an invoice. A blocked one has no original, and the
    /// reason is returned; any other printout of it says that the number is missing.
    pub fn gated(mut self, gate: PrintGate) -> Result<Self, &'static str> {
        self.allocation = match gate {
            PrintGate::Allowed => None,
            PrintGate::AllowedWithNote(note) => Some(note),
            PrintGate::Blocked(reason) if self.mark == Mark::Original => return Err(reason),
            PrintGate::Blocked(_) => Some(NO_ALLOCATION_YET.to_owned()),
        };
        Ok(self)
    }

    /// Who gave the allocation number. `None` when the page carries no number.
    pub fn allocation_source(&self) -> Option<&'static str> {
        let line = self.allocation.as_deref()?;
        line.contains(ALLOCATION_LABEL).then_some(ALLOCATION_SOURCE)
    }

    /// A sales document. The totals are the ones it was issued with.
    pub fn sales(
        heading: Heading,
        number: u32,
        content: &DocumentContent,
        vat_rate: u32,
        totals: DocumentTotals,
    ) -> Result<Self, DocumentError> {
        let rows = content
            .lines
            .iter()
            .map(|line| {
                Ok(vec![
                    line.description.clone(),
                    format_quantity(line.quantity),
                    format_ils(line.unit_price),
                    format_ils(line.total()?),
                ])
            })
            .collect::<Result<_, DocumentError>>()?;
        Ok(Self::new(
            heading,
            format!("{} מספר {number}", content.kind.label()),
            content.date,
            LINE_COLUMNS,
            rows,
            vat_totals(totals, Some(vat_rate)),
            &content.notes,
        ))
    }

    /// A credit note, with one line that names the document it reverses.
    pub fn credit_note(
        heading: Heading,
        number: u32,
        date: NaiveDate,
        original: &str,
        totals: DocumentTotals,
    ) -> Self {
        let row = vec![
            format!("זיכוי עבור {original}"),
            "1".to_owned(),
            format_ils(totals.subtotal),
            format_ils(totals.subtotal),
        ];
        Self::new(
            heading,
            format!("{} מספר {number}", crate::credit_note::LABEL),
            date,
            LINE_COLUMNS,
            vec![row],
            vat_totals(totals, None),
            "",
        )
    }

    /// A receipt: how the money was paid. `total` is the sum of the payments.
    pub fn receipt(heading: Heading, number: u32, content: &ReceiptContent, total: i64) -> Self {
        let paid: i64 = content.payments.iter().map(|payment| payment.amount).sum();
        let mut totals = Vec::new();
        // A receipt settles more than was paid when the customer withheld tax.
        if total > paid {
            totals.push(("התקבל בפועל".to_owned(), format_ils(paid)));
            totals.push(("ניכוי מס במקור".to_owned(), format_ils(total - paid)));
        }
        let summary = match content.payments.len() {
            0 | 1 => "סה\"כ התקבל".to_owned(),
            count => format!("סה\"כ התקבל ({count} תשלומים)"),
        };
        totals.push((summary, format_ils(total)));
        let rows = content
            .payments
            .iter()
            .map(|payment| {
                let details = match payment.method {
                    PaymentMethod::Cheque(c) => format!(
                        "צ'ק {}, בנק {}, סניף {}, פירעון {}",
                        c.number,
                        c.bank,
                        c.branch,
                        day(c.due)
                    ),
                    _ => String::new(),
                };
                vec![
                    payment.method.label().to_owned(),
                    details,
                    format_ils(payment.amount),
                ]
            })
            .collect();
        Self::new(
            heading,
            format!("קבלה מספר {number}"),
            content.date,
            PAYMENT_COLUMNS,
            rows,
            totals,
            &content.notes,
        )
    }

    /// Names what a receipt closes. `on_account` is the money that closes nothing.
    pub fn settling(mut self, settled: &[Settled], on_account: i64) -> Self {
        let purpose = if settled.is_empty() {
            "תשלום על החשבון"
        } else {
            "תשלום עבור מסמכים"
        };
        let mut lines = vec![format!("מהות התקבול: {purpose}")];
        lines.extend(settled.iter().map(|s| {
            format!(
                "{}: שולם {}, יתרה לתשלום {}",
                s.document,
                format_ils(s.paid),
                format_ils(s.balance)
            )
        }));
        if !settled.is_empty() && on_account > 0 {
            lines.push(format!("נותר על החשבון: {}", format_ils(on_account)));
        }
        self.settlement = lines;
        self
    }

    /// A receipt for a donation. The heading names the donor as frozen on the receipt.
    pub fn donation_receipt(
        heading: Heading,
        number: u32,
        content: &ReceiptContent,
        total: i64,
        donation: Donation,
    ) -> Self {
        Self {
            title: format!("קבלה על תרומה מספר {number}"),
            donation: Some(donation),
            ..Self::receipt(heading, number, content, total)
        }
    }

    /// The letter that sums up a donor's donations of a tax year. Each row holds the cells of
    /// one receipt: number, date, payment methods, report number, section 46 and amount.
    pub fn donor_summary(
        heading: Heading,
        year: i32,
        date: NaiveDate,
        rows: Vec<Vec<String>>,
        approved: i64,
        total: i64,
    ) -> Self {
        let totals = vec![
            ("מזה לפי סעיף 46".to_owned(), format_ils(approved)),
            ("סה\"כ תרומות".to_owned(), format_ils(total)),
        ];
        let title = format!("ריכוז תרומות לשנת המס {year}");
        Self::new(heading, title, date, SUMMARY_COLUMNS, rows, totals, "")
    }

    /// What must stand out above the addressee of a donation receipt or a donor summary.
    /// Empty for any other page.
    pub fn donation_headlines(&self) -> Vec<String> {
        if self.mark == Mark::Letter {
            return vec![NOT_A_RECEIPT.to_owned()];
        }
        let Some(donation) = &self.donation else {
            return Vec::new();
        };
        if !donation.approved {
            return Vec::new();
        }
        let report = match &donation.report_number {
            Some(number) => format!("מספר אישור דיווח התרומה לרשות המסים {number}"),
            None => "טרם דווח לרשות המסים".to_owned(),
        };
        vec![SECTION46_STATEMENT.to_owned(), report]
    }

    /// What the money was received for. Empty for any page but a receipt or a donor summary.
    pub fn purpose_lines(&self) -> Vec<String> {
        if self.mark == Mark::Letter {
            return vec!["להלן פירוט התרומות שהתקבלו מכם. תודה על התמיכה.".to_owned()];
        }
        let Some(donation) = &self.donation else {
            return self.settlement.clone();
        };
        let mut lines = vec!["מהות התקבול: תרומה".to_owned()];
        if !donation.purpose.is_empty() {
            lines.push(format!("ייעוד התרומה: {}", donation.purpose));
        }
        lines
    }

    /// The business details under its name, one per line.
    pub fn seller_lines(&self) -> Vec<String> {
        let seller = &self.seller;
        let tax_file = self.donation.as_ref().map(|d| &d.tax_file);
        [
            (seller.number_label.as_str(), &seller.number),
            ("כתובת", &seller.address),
            ("טלפון", &seller.phone),
            ("דוא\"ל", &seller.email),
        ]
        .into_iter()
        .chain(tax_file.map(|number| ("תיק מוסד אצל פקיד השומה", number)))
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| format!("{label}: {value}"))
        .collect()
    }

    pub fn recipient_lines(&self) -> Vec<String> {
        let recipient = &self.recipient;
        let donor = self.donation.as_ref().map(|d| &d.donor);
        let mut lines = match donor {
            // The name says that the donor is anonymous, and nothing else identifies them.
            Some(DonorId::Anonymous) => {
                return vec![
                    format!("שם התורם: {}", recipient.name),
                    format!("מספר זהות: {NO_ID_NUMBER}"),
                ];
            }
            None if self.mark == Mark::Letter => vec![
                format!("לכבוד: {}", recipient.name),
                format!("מספר תורם: {}", recipient.number),
            ],
            Some(_) => vec![
                format!("שם התורם: {}", recipient.name),
                format!("מספר תורם: {}", recipient.number),
            ],
            None => vec![
                format!("לכבוד: {}", recipient.name),
                format!("מספר לקוח: {}", recipient.number),
            ],
        };
        match donor {
            Some(DonorId::Person(id)) => lines.push(format!("מספר זהות: {id}")),
            Some(DonorId::Company(id)) => lines.push(format!("מספר תאגיד: {id}")),
            Some(DonorId::Foreign) => lines.push(format!("תושב חוץ, מספר: {FOREIGN_NUMBER}")),
            Some(DonorId::NoId) => lines.push(format!("מספר זהות: {NO_ID_NUMBER}")),
            Some(DonorId::Anonymous) => {}
            None if !recipient.tax_id.is_empty() => {
                lines.push(format!("מספר מזהה: {}", recipient.tax_id));
            }
            None => {}
        }
        if !recipient.address.is_empty() {
            lines.push(format!("כתובת: {}", recipient.address));
        }
        lines
    }

    pub fn to_html(&self) -> String {
        let title = escape(&self.title);
        let donation_style = if self.donation.is_some() {
            DONATION_BOX_STYLE
        } else if self.mark == Mark::Letter {
            DONATION_STYLE
        } else {
            ""
        };
        let allocation_style = if self.allocation.is_some() {
            ALLOCATION_STYLE
        } else {
            ""
        };
        // The number stands with the mark and the date, so the title line holds the kind alone.
        let (heading, number) = match self.title.rsplit_once(" מספר ") {
            Some((kind, number)) => (kind, Some(number)),
            None => (self.title.as_str(), None),
        };
        let footer = format!("{} · {}", self.seller.name, self.title);
        let page_style = page_footer_style(&footer);
        let mut html = format!(
            "<!doctype html>\n<html lang=\"he\" dir=\"rtl\">\n<head>\n<meta charset=\"utf-8\">\n\
             <title>{title}</title>\n<style>{STYLE}{page_style}{donation_style}{allocation_style}</style>\n</head>\n<body>\n<header>\n<div>\n\
             <p class=\"seller\">{}</p>\n",
            escape(&self.seller.name)
        );
        paragraphs(&mut html, &self.seller_lines());
        let _ = write!(
            html,
            "</div>\n<div class=\"meta\">\n<p class=\"mark\">{}</p>\n",
            self.mark.label()
        );
        if let Some(number) = number {
            let _ = writeln!(html, "<p class=\"number\">מספר {}</p>", escape(number));
        }
        let _ = write!(
            html,
            "<p>תאריך: <bdi dir=\"ltr\">{}</bdi></p>\n</div>\n</header>\n<h1>{}</h1>\n",
            day(self.date),
            escape(heading)
        );
        if self.cancelled {
            html.push_str("<p class=\"cancelled\">מסמך מבוטל</p>\n");
        }
        if let Some(line) = &self.allocation {
            let number = match line.split_once(ALLOCATION_LABEL) {
                Some((before, digits)) => format!(
                    "{}{ALLOCATION_LABEL}<bdi dir=\"ltr\">{}</bdi>",
                    escape(before),
                    escape(digits)
                ),
                None => escape(line),
            };
            let _ = writeln!(
                html,
                "<div class=\"allocation-box\">\n<p class=\"allocation\">{number}</p>"
            );
            if let Some(source) = self.allocation_source() {
                let _ = writeln!(html, "<p class=\"source\">{source}</p>");
            }
            html.push_str("</div>\n");
        }
        let headlines = self.donation_headlines();
        let approval = self.donation.is_some() && !headlines.is_empty();
        if approval {
            html.push_str("<div class=\"approval\">\n");
        }
        for line in headlines {
            let _ = writeln!(html, "<p class=\"donation\">{}</p>", escape(&line));
        }
        if approval {
            html.push_str("</div>\n");
        }
        paragraphs(&mut html, &self.purpose_lines());
        let party = if self.donation.is_some() {
            "party donor"
        } else {
            "party"
        };
        let _ = writeln!(html, "<section class=\"{party}\">");
        paragraphs(&mut html, &self.recipient_lines());
        html.push_str("</section>\n<table class=\"lines\">\n<thead><tr>");
        for column in self.columns {
            let class = if column.numeric { " class=\"num\"" } else { "" };
            let _ = write!(
                html,
                "<th{class} style=\"width:{}%\">{}</th>",
                column.width,
                escape(column.title)
            );
        }
        html.push_str("</tr></thead>\n<tbody>\n");
        for row in &self.rows {
            html.push_str("<tr>");
            for (cell, column) in row.iter().zip(self.columns) {
                html_cell(&mut html, cell, column);
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</tbody>\n</table>\n<table class=\"totals\">\n");
        for (label, amount) in &self.totals {
            total_row(&mut html, label, amount);
        }
        html.push_str("</table>\n");
        if !self.notes.is_empty() {
            let _ = writeln!(
                html,
                "<p class=\"notes\">הערות: {}</p>",
                escape(&self.notes)
            );
        }
        let _ = write!(
            html,
            "<p class=\"signature\">חתימה</p>\n<footer>{}</footer>\n</body>\n</html>\n",
            escape(&footer)
        );
        html
    }
}

// The height of a report sheet in points, shared by the HTML and the PDF so both break at the
// same rows. A4 less the margins of the sheet, with room to spare.
const REPORT_PAGE: u32 = 725;
/// The width between the margins of an A4 sheet, in points.
const REPORT_WIDTH: u32 = 504;
/// One wrapped line of a report table.
const REPORT_LINE: u32 = 13;
/// The padding and rule of a report table row.
const REPORT_ROW: u32 = 7;

/// A report over several pages. Every page repeats the header and the column titles, and opens
/// with the balance brought to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSheet {
    pub seller: Seller,
    pub title: String,
    /// What the report covers, one line each.
    pub details: Vec<String>,
    /// The day of printing.
    pub date: NaiveDate,
    pub columns: &'static [Column],
    pub rows: Vec<ReportRow>,
    /// The balance before the first row.
    pub opening: String,
    /// Label and amount, under the last row. The last one is set apart.
    pub totals: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRow {
    pub cells: Vec<String>,
    /// The balance after this row, as carried to the next page.
    pub balance: String,
}

/// One page of a report: the balance it opens with, and its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportPage<'a> {
    pub label: &'static str,
    pub balance: &'a str,
    pub rows: &'a [ReportRow],
}

impl ReportPage<'_> {
    /// The cells of the row that opens the page: the label in the widest column of words, the
    /// balance and its side in the last two.
    pub fn brought(&self, columns: &[Column]) -> Vec<String> {
        let mut cells = vec![String::new(); columns.len()];
        let words = columns
            .iter()
            .enumerate()
            .filter(|(_, column)| !column.numeric)
            .max_by_key(|(_, column)| column.width);
        if let Some((index, _)) = words {
            cells[index] = self.label.to_owned();
        }
        let (amount, side) = self.balance.split_once(' ').unwrap_or((self.balance, ""));
        if let [.., before, last] = cells.as_mut_slice() {
            amount.clone_into(before);
            side.clone_into(last);
        }
        cells
    }
}

/// How wide a letter may be, in hundredths of the font size. Never less than it is drawn.
fn advance(letter: char) -> u32 {
    match letter {
        'W' | 'M' | 'm' | 'w' | '@' | '%' => 100,
        'A'..='Z' => 75,
        ' ' | '.' | ',' | ':' | '/' | '\'' => 35,
        _ => 60,
    }
}

/// How many lines a text may take in a width of points at a font size of points.
fn wrapped(text: &str, width: u32, size: u32) -> u32 {
    let room = (width * 100 / size).max(100);
    let mut lines = 1;
    let mut used = 0;
    for word in text.split_whitespace() {
        let word_width: u32 = word.chars().map(advance).sum();
        let gap = if used == 0 { 0 } else { advance(' ') };
        if used + gap + word_width <= room {
            used += gap + word_width;
            continue;
        }
        if used > 0 {
            lines += 1;
            used = 0;
        }
        // A word wider than the line breaks between its letters.
        for letter in word.chars() {
            if used + advance(letter) > room {
                lines += 1;
                used = 0;
            }
            used += advance(letter);
        }
    }
    lines
}

impl ReportSheet {
    pub fn seller_lines(&self) -> Vec<String> {
        let seller = &self.seller;
        [
            (seller.number_label.as_str(), &seller.number),
            ("כתובת", &seller.address),
            ("טלפון", &seller.phone),
            ("דוא\"ל", &seller.email),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| format!("{label}: {value}"))
        .collect()
    }

    /// The footer of a page.
    pub fn footer(&self, page: usize, count: usize) -> String {
        format!(
            "{} · {} · עמוד {page} מתוך {count}",
            self.seller.name, self.title
        )
    }

    fn row_height(&self, cells: &[String]) -> u32 {
        let lines = cells.iter().zip(self.columns).map(|(cell, column)| {
            let width = REPORT_WIDTH * u32::from(column.width) / 100;
            // Numbers stay on one line.
            if column.numeric {
                1
            } else {
                wrapped(cell, width.saturating_sub(6), 9)
            }
        });
        REPORT_LINE * lines.max().unwrap_or(1) + REPORT_ROW
    }

    /// The height left for rows on each page.
    fn room(&self) -> u32 {
        // Beside the date of the page stands the business.
        let seller: u32 = self
            .seller_lines()
            .iter()
            .map(|line| 15 * wrapped(line, 340, 11))
            .sum();
        let business = 26 * wrapped(&self.seller.name, 340, 18) + seller;
        let details: u32 = self
            .details
            .iter()
            .map(|line| 15 * wrapped(line, REPORT_WIDTH, 11))
            .sum();
        // The rule, title, column titles, brought balance and footer.
        let fixed = 20 + 40 + 20 + 20 + 40;
        REPORT_PAGE.saturating_sub(business.max(60) + details + fixed)
    }

    /// The rows of every page. The totals stay with the last row.
    pub fn pages(&self) -> Vec<ReportPage<'_>> {
        let room = self.room();
        let totals = 20 + 20 * u32::try_from(self.totals.len()).unwrap_or(u32::MAX / 40);
        let mut starts = vec![0];
        let mut used = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let height = self.row_height(&row.cells);
            let tail = if index + 1 == self.rows.len() {
                totals
            } else {
                0
            };
            // A row too tall for any page still gets one of its own.
            if used > 0 && used + height + tail > room {
                starts.push(index);
                used = 0;
            }
            used += height;
        }
        let ends = starts.iter().skip(1).copied().chain([self.rows.len()]);
        starts
            .iter()
            .zip(ends)
            .map(|(&start, end)| {
                let (label, balance) = match start.checked_sub(1) {
                    Some(last) => ("יתרה מועברת", self.rows[last].balance.as_str()),
                    None => ("יתרת פתיחה", self.opening.as_str()),
                };
                ReportPage {
                    label,
                    balance,
                    rows: &self.rows[start..end],
                }
            })
            .collect()
    }

    pub fn to_html(&self) -> String {
        let title = escape(&self.title);
        let mut html = format!(
            "<!doctype html>\n<html lang=\"he\" dir=\"rtl\">\n<head>\n<meta charset=\"utf-8\">\n\
             <title>{title}</title>\n<style>{STYLE}{REPORT_STYLE}</style>\n</head>\n<body>\n"
        );
        let pages = self.pages();
        for (index, page) in pages.iter().enumerate() {
            let _ = write!(
                html,
                "<section class=\"sheet\">\n<header>\n<div>\n<p class=\"seller\">{}</p>\n",
                escape(&self.seller.name)
            );
            paragraphs(&mut html, &self.seller_lines());
            let _ = write!(
                html,
                "</div>\n<div class=\"meta\">\n<p>הופק: <bdi dir=\"ltr\">{}</bdi></p>\n\
                 <p>עמוד {} מתוך {}</p>\n</div>\n</header>\n<h1>{title}</h1>\n",
                day(self.date),
                index + 1,
                pages.len()
            );
            paragraphs(&mut html, &self.details);
            html.push_str("<table class=\"lines report\">\n<thead><tr>");
            for column in self.columns {
                let class = if column.numeric { " class=\"num\"" } else { "" };
                let _ = write!(
                    html,
                    "<th{class} style=\"width:{}%\">{}</th>",
                    column.width,
                    escape(column.title)
                );
            }
            html.push_str("</tr></thead>\n<tbody>\n");
            self.html_row(&mut html, " class=\"brought\"", &page.brought(self.columns));
            for row in page.rows {
                self.html_row(&mut html, "", &row.cells);
            }
            html.push_str("</tbody>\n</table>\n");
            if index + 1 == pages.len() {
                html.push_str("<table class=\"totals\">\n");
                for (label, amount) in &self.totals {
                    total_row(&mut html, label, amount);
                }
                html.push_str("</table>\n");
            }
            let _ = write!(
                html,
                "<p class=\"sheet-foot\">{}</p>\n</section>\n",
                escape(&self.footer(index + 1, pages.len()))
            );
        }
        html.push_str("</body>\n</html>\n");
        html
    }

    fn html_row(&self, html: &mut String, class: &str, cells: &[String]) {
        let _ = write!(html, "<tr{class}>");
        for (cell, column) in cells.iter().zip(self.columns) {
            html_cell(html, cell, column);
        }
        html.push_str("</tr>\n");
    }
}

const REPORT_STYLE: &str = "
.sheet + .sheet { break-before: page; margin-top: 32px; }
@media print { .sheet + .sheet { margin-top: 0; } }
h1 { margin: 12px 0 4px; }
.report { table-layout: fixed; margin-top: 8px; font-size: 9pt; line-height: 13pt; }
.report th, .report td { padding: 3pt; }
.brought td { font-weight: 700; background: #f4f4f2; }
.sheet-foot { margin-top: 12px; font-size: 9pt; color: #4a4a4a; text-align: center; }
";

fn html_cell(html: &mut String, cell: &str, column: &Column) {
    let cell = escape(cell);
    let _ = if column.numeric {
        write!(html, "<td class=\"num\"><bdi dir=\"ltr\">{cell}</bdi></td>")
    } else {
        write!(html, "<td>{cell}</td>")
    };
}

fn total_row(html: &mut String, label: &str, amount: &str) {
    let _ = writeln!(
        html,
        "<tr><th>{}</th><td class=\"num\"><bdi dir=\"ltr\">{}</bdi></td></tr>",
        escape(label),
        escape(amount)
    );
}

// Spacing steps by 4px. Assistant has no equal-width digits, so numbers use a face that does.
const STYLE: &str = "
@page { size: A4; margin: 16mm 16mm 20mm; }
* { -webkit-print-color-adjust: exact; print-color-adjust: exact; }
body { font-family: Assistant, Arial, sans-serif; color: #141414; background: #fff;
       max-width: 178mm; margin: 0 auto; padding: 8px; font-size: 11pt; line-height: 1.4; }
p { margin: 0; }
header { display: grid; grid-template-columns: 1fr auto; column-gap: 32px; align-items: start;
         border-bottom: 2px solid #141414; padding-bottom: 16px; }
.seller { font-size: 18pt; font-weight: 700; margin-bottom: 4px; }
.meta { text-align: left; }
.mark { font-size: 16pt; font-weight: 700; margin-bottom: 4px; }
.number { font-size: 13pt; font-weight: 700; }
h1 { font-size: 16pt; margin: 24px 0 8px; }
.cancelled { display: inline-block; margin: 0 0 12px; padding: 4px 16px; font-size: 16pt;
             font-weight: 700; color: #a00; border: 3px double #a00; transform: rotate(-3deg); }
.party { margin: 16px 0 24px; padding: 12px 16px; background: #f4f4f2; break-inside: avoid; }
.party p:first-child { font-weight: 700; }
table { border-collapse: collapse; }
.lines { width: 100%; }
th, td { text-align: right; padding: 8px; vertical-align: top; }
.lines th { font-size: 9.5pt; color: #4a4a4a; border-bottom: 1px solid #8a8a8a; }
.lines td { border-bottom: 1px solid #e2e2e2; overflow-wrap: anywhere; }
.lines tr { break-inside: avoid; }
.num { text-align: left; white-space: nowrap; font-variant-numeric: tabular-nums; }
td.num { font-family: Arial, 'Liberation Sans', Helvetica, sans-serif; overflow-wrap: normal; }
.totals { margin: 16px auto 0 0; min-width: 45%; break-inside: avoid; }
.totals th, .totals td { padding: 4px 8px; }
.totals th { font-weight: 400; }
.totals tr:last-child > * { font-size: 13pt; font-weight: 700; background: #f4f4f2;
                            border-top: 2px solid #141414; padding: 8px; }
.notes { margin-top: 24px; padding: 12px 16px; border: 1px solid #d6d6d6; white-space: pre-wrap;
         break-inside: avoid; }
.signature { width: 60mm; margin: 64px auto 0 0; border-top: 1px solid #141414; padding-top: 4px;
             break-inside: avoid; }
footer { margin-top: 32px; padding-top: 8px; border-top: 1px solid #d6d6d6; font-size: 9pt;
         color: #4a4a4a; text-align: center; }
@media print { body { padding: 0; } footer { display: none; } }
";

const DONATION_STYLE: &str =
    ".donation { font-size: 13pt; font-weight: 700; margin-bottom: 4px; }\n";
const ALLOCATION_STYLE: &str = ".allocation { font-size: 13pt; font-weight: 700; }\n\
     .allocation-box { display: table; margin: 8px 0 16px; padding: 8px 16px; border: 1.5px solid #141414; \
     break-inside: avoid; }\n\
     .source { font-size: 9pt; color: #4a4a4a; }\n";
const DONATION_BOX_STYLE: &str = ".donation { font-size: 13pt; font-weight: 700; }\n\
     .approval { display: table; margin: 8px 0 16px; padding: 8px 16px; border: 1.5px solid #141414; \
     break-inside: avoid; }\n\
     .donor { background: #fff; border: 1.5px solid #141414; }\n";

/// The footer of every printed sheet, with its page number. The footer element stands in for
/// it on screen, where there are no sheets.
fn page_footer_style(text: &str) -> String {
    format!(
        "@page {{ @bottom-center {{ content: \"{} · עמוד \" counter(page) \" מתוך \" counter(pages); \
         font-family: Assistant, Arial, sans-serif; font-size: 9pt; color: #4a4a4a; }} }}\n",
        css_string(text)
    )
}

/// Text inside a CSS string. Every ASCII mark is written as an escape, so none can end the
/// string or the style element.
fn css_string(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() || (c.is_ascii_punctuation() || c == '\\') {
            let _ = write!(out, "\\{:x} ", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

fn paragraphs(html: &mut String, lines: &[String]) {
    for line in lines {
        let _ = writeln!(html, "<p>{}</p>", escape(line));
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
