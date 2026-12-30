//! The donations group of the settings: the public institution behind the book, its section 46
//! approval and the account donations are posted to.

use auden_store::{BookDb, CodeList, Institution, InstitutionKind, RegisterCode, StoreError};
use chrono::NaiveDate;
use gpui::{Context, Div, div, prelude::*, px};

use crate::documents::{day, parse_day};
use crate::kit::{self, t};
use crate::settings::Settings;

/// The group's values as typed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Draft {
    pub kind: Option<InstitutionKind>,
    pub tax_file: String,
    pub from: String,
    pub until: String,
    pub account: Option<u32>,
}

/// One message per row that can be refused.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Errors {
    pub from: Option<String>,
    pub until: Option<String>,
}

impl Draft {
    pub fn new(stored: &Institution) -> Self {
        let text = |date: Option<NaiveDate>| date.map(day).unwrap_or_default();
        Draft {
            kind: stored.kind,
            tax_file: stored.tax_file.clone(),
            from: text(stored.section46_from),
            until: text(stored.section46_until),
            account: stored.donation_income_account,
        }
    }

    pub fn check(&self) -> Result<Institution, Errors> {
        match (parse_day(&self.from), parse_day(&self.until)) {
            (Ok(Some(from)), Ok(Some(until))) if from > until => Err(Errors {
                from: None,
                until: Some(StoreError::ApprovalPeriod { from, until }.to_string()),
            }),
            (Ok(from), Ok(until)) => Ok(Institution {
                kind: self.kind,
                tax_file: self.tax_file.trim().to_owned(),
                section46_from: from,
                section46_until: until,
                donation_income_account: self.account,
            }),
            (from, until) => Err(Errors {
                from: from.err(),
                until: until.err(),
            }),
        }
    }

    /// Whether there is anything beyond the choice of being an institution.
    fn used(&self) -> bool {
        *self != Draft::default()
    }
}

/// A public institution needs a receipt type to issue a donation with, and no screen adds one,
/// so a book that has none gets the two there are.
pub fn ensure_receipt_types(book: &BookDb) -> Result<(), StoreError> {
    let codes = book.register_codes(CodeList::ReceiptType)?;
    if codes.iter().any(|c| c.section46 || c.donation) {
        return Ok(());
    }
    let last = codes.iter().map(|c| c.code).max().unwrap_or(0);
    for (offset, name, section46) in [
        (1, "תרומה לפי סעיף 46", true),
        (2, "תרומה ללא סעיף 46", false),
    ] {
        book.save_register_code(
            CodeList::ReceiptType,
            &RegisterCode {
                code: last.saturating_add(offset),
                name: name.to_owned(),
                section46,
                donation: !section46,
            },
        )?;
    }
    Ok(())
}

pub fn section(page: &Settings, cx: &mut Context<Settings>) -> Div {
    let draft = page.donation_draft(cx);
    let errors = draft.check().err().unwrap_or_default();
    let view = cx.entity();
    let selected = draft.kind.map_or(0, |kind| {
        1 + InstitutionKind::ALL
            .iter()
            .position(|&k| k == kind)
            .unwrap_or(0)
    });
    let labels = std::iter::once("לא מוסד ציבורי")
        .chain(InstitutionKind::ALL.map(InstitutionKind::label))
        .map(t);
    let kind = kit::combo(
        "settings-institution",
        kit::choices(labels),
        selected,
        move |i, _, cx| {
            view.update(cx, |this, cx| {
                let kind = i.checked_sub(1).map(|i| InstitutionKind::ALL[i]);
                this.set_institution_kind(kind, cx);
            })
        },
    );
    let mut rows = vec![
        kit::setting(t("סוג המוסד"))
            .sub(t("מוסד ציבורי יכול להפיק קבלות תרומה"))
            .end(kind),
    ];
    if draft.used() {
        // Where the typed period stands today.
        let status = draft.check().ok().map(|i| {
            let status = i.approval_on(chrono::Local::now().date_naive());
            (status.is_valid(), status.describe())
        });
        let (valid, words) = status.unwrap_or((true, String::new()));
        let expired = (!valid && !draft.until.trim().is_empty()).then(|| words.clone());
        rows.push(
            kit::setting(t("מספר תיק במס הכנסה"))
                .end(div().w(px(260.)).child(page.boxed(&page.tax_file, cx))),
        );
        rows.push(
            kit::setting(t("תחילת אישור סעיף 46"))
                .sub(t("יום/חודש/שנה, אפשר להשאיר ריק"))
                .err(errors.from.map(|e| t(&e)))
                .end(div().w(px(160.)).child(page.boxed(&page.from, cx))),
        );
        rows.push(
            kit::setting(t("סיום אישור סעיף 46"))
                .sub((!words.is_empty()).then(|| t(&words)))
                .err(errors.until.or(expired).map(|e| t(&e)))
                .end(div().w(px(160.)).child(page.boxed(&page.until, cx))),
        );
        rows.push(
            kit::setting(t("חשבון הכנסות מתרומות"))
                .sub(t("לכאן נרשמות קבלות התרומה"))
                .end(page.account.clone()),
        );
    }
    kit::group(t("תרומות")).child(kit::stack(rows))
}
