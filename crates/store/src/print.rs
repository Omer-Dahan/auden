//! Gathers what a printed document shows from the book, and writes it as HTML and PDF files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use auden_core::account::Side;
use auden_core::document::DocumentTotals;
use auden_core::journal::{JournalEntry, parse_date};
use auden_core::money::format_ils;
use auden_core::print::{
    Column, Donation, DonorId, Heading, Mark, PrintPage, Recipient, ReportRow, ReportSheet, Seller,
    Settled, day,
};
use auden_core::report::{Period, balance_side, contra_accounts};
use auden_core::tax_allocation::print_gate;
use rusqlite::{OptionalExtension, params};

use crate::{BookDb, DonationError, DonationRecord, DonorIdentity, JournalFilter, StoreError, pdf};

/// Which document to print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintSource {
    /// An issued sales document, by id.
    Document(i64),
    Receipt(u32),
    CreditNote(u32),
    /// The letter that sums up the donations of one donor card in a tax year. It is always
    /// marked [`Mark::Letter`].
    DonorSummary {
        customer: i64,
        year: i32,
    },
}

/// The files of one printout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintFiles {
    pub html: PathBuf,
    pub pdf: PathBuf,
}

const fn column(title: &'static str, width: u8, numeric: bool) -> Column {
    Column {
        title,
        width,
        numeric,
    }
}

const LEDGER_COLUMNS: &[Column] = &[
    column("תאריך", 11, true),
    column("אסמכתא", 11, false),
    column("תיאור", 20, false),
    column("חשבון נגדי", 13, false),
    column("חובה", 13, true),
    column("זכות", 13, true),
    column("יתרה", 13, true),
    column("צד", 6, false),
];

fn write_files(
    folder: &Path,
    stem: &str,
    html: &str,
    pdf: &[u8],
) -> Result<PrintFiles, StoreError> {
    let files = PrintFiles {
        html: folder.join(format!("{stem}.html")),
        pdf: folder.join(format!("{stem}.pdf")),
    };
    crate::create_data_dirs(folder)?;
    crate::create_data_file(&files.html)?;
    crate::create_data_file(&files.pdf)?;
    std::fs::write(&files.html, html)?;
    std::fs::write(&files.pdf, pdf)?;
    Ok(files)
}

/// A balance without its sign, and the side it is on.
fn balance_parts(balance: i64) -> (String, &'static str) {
    let side = balance_side(balance).map_or("", Side::label);
    (format_amount(balance.saturating_abs()), side)
}

/// An amount in a column whose report says it is in shekels.
fn format_amount(amount: i64) -> String {
    format_ils(amount).replace('₪', "")
}

impl BookDb {
    pub fn print_page(&self, source: PrintSource, mark: Mark) -> Result<PrintPage, StoreError> {
        Ok(self.numbered_page(source, mark)?.1)
    }

    /// Writes the page into the folder, creating it if needed. Printing the same document with
    /// the same mark again replaces its files.
    pub fn export_print(
        &self,
        source: PrintSource,
        mark: Mark,
        folder: &Path,
    ) -> Result<PrintFiles, StoreError> {
        let (number, page) = self.numbered_page(source, mark)?;
        // Documents of different types are numbered separately.
        let kind = match source {
            PrintSource::Document(id) => self.document(id)?.content.kind.code().to_owned(),
            PrintSource::Receipt(_) => "receipt".to_owned(),
            PrintSource::CreditNote(_) => "credit".to_owned(),
            PrintSource::DonorSummary { customer, .. } => format!("donations-{customer}"),
        };
        let mark = page.mark;
        let stem = format!("{kind}-{number}");
        let stem = format!("{stem}-{}", mark.code());
        write_files(folder, &stem, &page.to_html(), &pdf::render(&page)?)
    }

    /// The ledger of one account over a period, as report sheets.
    pub fn ledger_sheet(&self, code: u32, period: Period) -> Result<ReportSheet, StoreError> {
        let accounts = self.list_accounts()?;
        let name = |code: u32| {
            let account = accounts.iter().find(|account| account.code == code);
            format!("{code} {}", account.map_or("", |a| a.name.as_str()))
        };
        if !accounts.iter().any(|account| account.code == code) {
            return Err(StoreError::AccountNotFound(code));
        }
        let ledger = self.ledger(code, period)?;
        let filter = JournalFilter {
            from: Some(period.from()),
            to: Some(period.to()),
            account: Some(code),
            ..Default::default()
        };
        let entries: HashMap<i64, JournalEntry> = self
            .find_entries(&filter)?
            .into_iter()
            .map(|found| (found.id, found.entry))
            .collect();

        let (mut debit, mut credit) = (0_i64, 0_i64);
        let rows = ledger
            .lines
            .iter()
            .map(|line| {
                let contra = line
                    .entry_id
                    .and_then(|id| entries.get(&id))
                    .map(|entry| contra_accounts(entry, line.side, code))
                    .unwrap_or_default();
                let contra = match contra[..] {
                    [] => String::new(),
                    [one] => name(one),
                    _ => "כמה חשבונות".to_owned(),
                };
                let amount = format_amount(line.amount);
                let (owed, paid) = match line.side {
                    Side::Debit => {
                        debit = debit.saturating_add(line.amount);
                        (amount, String::new())
                    }
                    Side::Credit => {
                        credit = credit.saturating_add(line.amount);
                        (String::new(), amount)
                    }
                };
                let (balance, side) = balance_parts(line.balance);
                ReportRow {
                    balance: format!("{balance} {side}").trim_end().to_owned(),
                    cells: vec![
                        day(line.date),
                        format!("{} ({})", line.reference, line.number),
                        line.description.clone(),
                        contra,
                        owed,
                        paid,
                        balance,
                        side.to_owned(),
                    ],
                }
            })
            .collect();

        let (opening, opening_side) = balance_parts(ledger.opening);
        let closing = match balance_side(ledger.closing) {
            Some(side) => format!("יתרת סגירה ({})", side.label()),
            None => "יתרת סגירה".to_owned(),
        };
        let mut details = vec![
            format!("חשבון: {}", name(code)),
            format!(
                "תקופה: {} עד {}. הסכומים בשקלים",
                day(period.from()),
                day(period.to())
            ),
        ];
        match ledger.drafts {
            0 => {}
            1 => details.push("טיוטה אחת לא נכללת".to_owned()),
            n => details.push(format!("{n} טיוטות לא נכללות")),
        }
        Ok(ReportSheet {
            seller: self.seller()?,
            title: "כרטסת".to_owned(),
            details,
            date: chrono::Local::now().date_naive(),
            columns: LEDGER_COLUMNS,
            rows,
            opening: format!("{opening} {opening_side}").trim_end().to_owned(),
            totals: vec![
                ("סה\"כ חובה".to_owned(), format_ils(debit)),
                ("סה\"כ זכות".to_owned(), format_ils(credit)),
                (closing, format_ils(ledger.closing.saturating_abs())),
            ],
        })
    }

    /// Writes the ledger sheets into the folder, replacing those of the same period.
    pub fn export_ledger_print(
        &self,
        code: u32,
        period: Period,
        folder: &Path,
    ) -> Result<PrintFiles, StoreError> {
        let sheet = self.ledger_sheet(code, period)?;
        let stem = format!("ledger-{code}-{}_{}", period.from(), period.to());
        write_files(
            folder,
            &stem,
            &sheet.to_html(),
            &pdf::render_report(&sheet)?,
        )
    }

    /// The numbers of the credit notes issued against a document.
    pub fn credit_numbers(&self, document_id: i64) -> Result<Vec<u32>, StoreError> {
        let mut statement = self
            .connection()
            .prepare("SELECT number FROM credit_note WHERE document_id = ?1 ORDER BY number")?;
        let numbers = statement
            .query_map([document_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(numbers)
    }

    fn numbered_page(
        &self,
        source: PrintSource,
        mark: Mark,
    ) -> Result<(u32, PrintPage), StoreError> {
        match source {
            PrintSource::DonorSummary { customer, year } => {
                Ok((year.unsigned_abs(), self.donor_letter(customer, year)?))
            }
            PrintSource::Document(id) => {
                let document = self.document(id)?;
                let number = document.number.ok_or(StoreError::PrintDraft)?;
                let heading =
                    self.heading(document.content.customer, mark, document.is_cancelled())?;
                let page = PrintPage::sales(
                    heading,
                    number,
                    &document.content,
                    document.vat_rate,
                    document.totals,
                )?
                .gated(print_gate(self.tax_allocation(id)?.as_ref()))
                .map_err(StoreError::AllocationMissing)?;
                Ok((number, page))
            }
            PrintSource::Receipt(number) => {
                let receipt = self.receipt(number)?;
                let cancelled = receipt.cancelled_on.is_some();
                let mut heading = self.heading(receipt.content.customer, mark, cancelled)?;
                let page = match self.donation_record(number)? {
                    Some(record) => {
                        heading.recipient.name.clone_from(&record.donor_name);
                        let donation = self.printed_donation(number, mark, record)?;
                        PrintPage::donation_receipt(
                            heading,
                            number,
                            &receipt.content,
                            receipt.total,
                            donation,
                        )
                    }
                    None => {
                        let page =
                            PrintPage::receipt(heading, number, &receipt.content, receipt.total);
                        // A cancelled receipt no longer closes anything.
                        if cancelled {
                            page
                        } else {
                            page.settling(&self.settled_by(number)?, receipt.unallocated)
                        }
                    }
                };
                Ok((number, page))
            }
            PrintSource::CreditNote(number) => {
                let (document_id, date, total, vat) = self
                    .connection()
                    .query_row(
                        "SELECT document_id, date, amount, vat FROM credit_note WHERE number = ?1",
                        params![number],
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, i64>(2)?,
                                row.get::<_, i64>(3)?,
                            ))
                        },
                    )
                    .optional()?
                    .ok_or(StoreError::CreditNoteNotFound(number))?;
                let original = self.document(document_id)?;
                let name = format!(
                    "{} מספר {}",
                    original.content.kind.label(),
                    original.number.ok_or(StoreError::PrintDraft)?
                );
                let heading = self.heading(original.content.customer, mark, false)?;
                let totals = DocumentTotals {
                    subtotal: total - vat,
                    vat,
                    total,
                };
                let page =
                    PrintPage::credit_note(heading, number, parse_date(&date)?, &name, totals);
                Ok((number, page))
            }
        }
    }

    /// The documents a receipt closes. The balance counts what was paid and credited up to
    /// this receipt, so a later copy says the same as the original.
    fn settled_by(&self, receipt: u32) -> Result<Vec<Settled>, StoreError> {
        let mut statement = self.connection().prepare(
            "SELECT c.document_id, SUM(c.amount), d.total \
             - (SELECT COALESCE(SUM(amount), 0) FROM receipt_closing \
             WHERE document_id = d.id AND id <= MAX(c.id)) \
             - (SELECT COALESCE(SUM(cc.amount), 0) FROM credit_closing cc \
             JOIN credit_note n ON n.number = cc.credit_number \
             WHERE cc.document_id = d.id AND n.date <= r.date) \
             - (SELECT COALESCE(SUM(amount), 0) FROM credit_note \
             WHERE document_id = d.id AND date <= r.date) \
             FROM receipt_closing c JOIN document d ON d.id = c.document_id \
             JOIN receipt r ON r.number = c.receipt_number \
             WHERE c.receipt_number = ?1 GROUP BY c.document_id ORDER BY MIN(c.id)",
        )?;
        let closings = statement
            .query_map([receipt], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        closings
            .into_iter()
            .map(|(id, paid, balance)| {
                let document = self.document(id)?;
                Ok(Settled {
                    document: format!(
                        "{} מספר {}",
                        document.content.kind.label(),
                        document.number.ok_or(StoreError::PrintDraft)?
                    ),
                    paid,
                    balance: balance.max(0),
                })
            })
            .collect()
    }

    fn donor_letter(&self, customer: i64, year: i32) -> Result<PrintPage, StoreError> {
        let Some(donor) = self.donor_summaries(year, Some(customer))?.pop() else {
            return Err(DonationError::NothingDonated(year).into());
        };
        let mut heading = self.heading(customer, Mark::Letter, false)?;
        heading.recipient.name.clone_from(&donor.name);
        heading.recipient.tax_id = donor.id_number.clone().unwrap_or_default();
        let rows = donor
            .lines
            .iter()
            .map(|line| {
                vec![
                    line.receipt.to_string(),
                    day(line.date),
                    line.methods.clone(),
                    line.report_text().to_owned(),
                    line.approval_text().to_owned(),
                    format_ils(line.amount),
                ]
            })
            .collect();
        Ok(PrintPage::donor_summary(
            heading,
            year,
            chrono::Local::now().date_naive(),
            rows,
            donor.approved_total(),
            donor.total(),
        ))
    }

    /// The donation part of a printout. The original of a section 46 receipt waits for the
    /// report number, which is a condition of the approval.
    fn printed_donation(
        &self,
        number: u32,
        mark: Mark,
        record: DonationRecord,
    ) -> Result<Donation, StoreError> {
        let report_number: Option<String> = self
            .connection()
            .query_row(
                "SELECT report_number FROM donation_report \
                 WHERE receipt_number = ?1 AND cancellation = 0",
                [number],
                |row| row.get(0),
            )
            .optional()?;
        if mark == Mark::Original && record.approved && report_number.is_none() {
            return Err(DonationError::OriginalUnreported(number).into());
        }
        let id = record.id_number.unwrap_or_default();
        Ok(Donation {
            donor: match record.identity {
                DonorIdentity::Person => DonorId::Person(id),
                DonorIdentity::Company => DonorId::Company(id),
                DonorIdentity::Foreign => DonorId::Foreign,
                DonorIdentity::NoId => DonorId::NoId,
                DonorIdentity::Anonymous => DonorId::Anonymous,
            },
            approved: record.approved,
            report_number,
            tax_file: self.institution()?.tax_file,
            purpose: record.purpose,
        })
    }

    fn seller(&self) -> Result<Seller, StoreError> {
        let header = self.profile()?.header;
        let number_label = match self.institution()?.kind {
            // An institution is usually VAT exempt, but is not an exempt dealer.
            Some(kind) => kind.number_label(),
            None if self.vat_exempt() => "עוסק פטור",
            None if self.single_entry() => "עוסק מורשה",
            None => "ח.פ",
        };
        Ok(Seller {
            name: header.name,
            number_label: number_label.to_owned(),
            number: header.number,
            address: header.address,
            phone: header.phone,
            email: header.email,
        })
    }

    fn heading(&self, customer: i64, mark: Mark, cancelled: bool) -> Result<Heading, StoreError> {
        let seller = self.seller()?;
        let card = self.find_customer(customer)?.customer;
        let address: Vec<&str> = [card.address.as_str(), card.city.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        Ok(Heading {
            seller,
            recipient: Recipient {
                name: card.name,
                number: customer,
                tax_id: card
                    .tax_id
                    .map(|id| id.as_str().to_owned())
                    .unwrap_or_default(),
                address: address.join(", "),
            },
            mark,
            cancelled,
        })
    }
}
