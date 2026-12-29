use auden_core::aging::{Bucket, OpenItem, aging, balance};
use chrono::{Days, NaiveDate};

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

fn item(customer: i64, due: NaiveDate, balance: i64) -> OpenItem {
    OpenItem {
        customer,
        date: date(1, 1),
        due: Some(due),
        payment_days: 0,
        balance,
    }
}

#[test]
fn bucket_boundaries() {
    let due = date(1, 1);
    let cases = [
        (0, Bucket::NotDue),
        (1, Bucket::UpTo30),
        (30, Bucket::UpTo30),
        (31, Bucket::UpTo60),
        (60, Bucket::UpTo60),
        (61, Bucket::UpTo90),
        (90, Bucket::UpTo90),
        (91, Bucket::Over90),
    ];
    for (days, bucket) in cases {
        let as_of = due.checked_add_days(Days::new(days)).unwrap();
        assert_eq!(Bucket::of(due, as_of), bucket, "{days} days past due");
    }
    assert_eq!(
        Bucket::of(due, date(1, 1).pred_opt().unwrap()),
        Bucket::NotDue
    );
}

#[test]
fn due_date_follows_payment_terms_unless_explicit() {
    let mut open = OpenItem {
        customer: 1,
        date: date(1, 15),
        due: None,
        payment_days: 30,
        balance: 100,
    };
    assert_eq!(open.due_date(), date(2, 14));
    open.due = Some(date(1, 20));
    assert_eq!(open.due_date(), date(1, 20));
}

#[test]
fn balance_equals_the_sum_of_open_documents() {
    let items = [
        item(1, date(6, 1), 10_000),
        item(1, date(5, 1), 2_550),
        item(1, date(1, 1), 1),
    ];
    assert_eq!(balance(&items, &[]).unwrap(), 12_551);
    let report = aging(&items, &[], date(6, 1)).unwrap();
    assert_eq!(report.totals.total, 12_551);
    assert_eq!(report.totals.buckets.iter().sum::<i64>(), 12_551);
}

#[test]
fn report_has_a_row_per_customer_and_totals() {
    let items = [
        item(2, date(6, 30), 500),
        item(1, date(5, 31), 300),
        item(2, date(1, 1), 200),
    ];
    let report = aging(&items, &[], date(6, 30)).unwrap();

    let customers: Vec<i64> = report.rows.iter().map(|row| row.0).collect();
    assert_eq!(customers, [1, 2]);
    let second = report.rows[1].1;
    assert_eq!(second.get(Bucket::NotDue), 500);
    assert_eq!(second.get(Bucket::Over90), 200);
    assert_eq!(second.total, 700);
    assert_eq!(report.totals.get(Bucket::UpTo30), 300);
    assert_eq!(report.totals.total, 1_000);
}
