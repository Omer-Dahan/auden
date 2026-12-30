use std::collections::BTreeSet;

use auden_core::account::Side::{self, Credit, Debit};
use auden_core::card_match::{
    CardLine, CardMatchError, LineId, MatchGroup, card_state, check_group,
};
use auden_core::journal::EntryStatus;
use chrono::NaiveDate;

const CUSTOMER: u32 = 3000;

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

fn id(entry: i64) -> LineId {
    LineId { entry, line: 1 }
}

fn line(entry: i64, side: Side, amount: i64) -> CardLine {
    CardLine {
        id: id(entry),
        account: CUSTOMER,
        date: day(1),
        status: EntryStatus::Open,
        side,
        amount,
        currency: None,
    }
}

fn check(lines: &[CardLine]) -> Result<(), CardMatchError> {
    check_group(lines, &BTreeSet::new())
}

#[test]
fn balanced_groups_are_accepted() {
    let one_to_one = [line(1, Debit, 500), line(2, Credit, 500)];
    let one_to_three = [
        line(1, Debit, 600),
        line(2, Credit, 100),
        line(3, Credit, 200),
        line(4, Credit, 300),
    ];
    let two_to_two = [
        line(1, Debit, 150),
        line(2, Debit, 250),
        line(3, Credit, 300),
        line(4, Credit, 100),
    ];
    assert_eq!(check(&one_to_one), Ok(()));
    assert_eq!(check(&one_to_three), Ok(()));
    assert_eq!(check(&two_to_two), Ok(()));
}

#[test]
fn a_difference_of_one_agora_is_refused() {
    let error = check(&[line(1, Debit, 10_000), line(2, Credit, 9_999)]).unwrap_err();
    assert_eq!(
        error,
        CardMatchError::Unbalanced {
            debit: 10_000,
            credit: 9_999
        }
    );
    assert_eq!(
        error.to_string(),
        "סכום החובה 100.00 שונה מסכום הזכות 99.99"
    );
}

#[test]
fn a_different_account_is_refused() {
    let mut other = line(2, Credit, 500);
    other.account = 3001;
    assert_eq!(
        check(&[line(1, Debit, 500), other]),
        Err(CardMatchError::DifferentAccounts)
    );
}

#[test]
fn a_draft_entry_is_refused() {
    let mut draft = line(2, Credit, 500);
    draft.status = EntryStatus::Draft;
    assert_eq!(
        check(&[line(1, Debit, 500), draft]),
        Err(CardMatchError::NotOpen(id(2)))
    );
}

#[test]
fn a_foreign_currency_line_is_refused() {
    let mut foreign = line(2, Credit, 500);
    foreign.currency = Some("USD".to_owned());
    assert_eq!(
        check(&[line(1, Debit, 500), foreign]),
        Err(CardMatchError::ForeignCurrency(id(2)))
    );
}

#[test]
fn a_repeated_or_already_matched_line_is_refused() {
    let repeated = [
        line(1, Debit, 1000),
        line(2, Credit, 500),
        line(2, Credit, 500),
    ];
    assert_eq!(check(&repeated), Err(CardMatchError::RepeatedLine(id(2))));
    let pair = [line(1, Debit, 500), line(2, Credit, 500)];
    assert_eq!(
        check_group(&pair, &BTreeSet::from([id(2)])),
        Err(CardMatchError::AlreadyMatched(id(2)))
    );
}

#[test]
fn one_side_or_one_line_is_refused() {
    let debits = [line(1, Debit, 500), line(2, Debit, 500)];
    assert_eq!(check(&debits), Err(CardMatchError::OneSided));
    assert_eq!(check(&debits[..1]), Err(CardMatchError::TooFewLines));
    assert_eq!(check(&[]), Err(CardMatchError::TooFewLines));
}

#[test]
fn a_group_counts_only_once_all_its_lines_are_dated() {
    let mut payment = line(2, Credit, 500);
    payment.date = day(20);
    let mut draft = line(4, Debit, 900);
    draft.status = EntryStatus::Draft;
    let lines = [line(1, Debit, 500), payment, line(3, Debit, 70), draft];
    let groups = [MatchGroup {
        id: 7,
        lines: vec![id(1), id(2)],
    }];

    let before = card_state(CUSTOMER, &lines, &groups, day(10)).unwrap();
    assert_eq!(before.balance(), 570);
    assert!(before.groups.is_empty());
    assert_eq!(before.unmatched, [lines[0].clone(), lines[2].clone()]);

    let after = card_state(CUSTOMER, &lines, &groups, day(20)).unwrap();
    assert_eq!((after.debit, after.credit), (570, 500));
    assert_eq!(after.groups, [7]);
    assert_eq!(after.unmatched, [lines[2].clone()]);
}
