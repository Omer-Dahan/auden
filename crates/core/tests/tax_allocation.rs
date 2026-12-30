use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_core::document::DocumentKind;
use auden_core::tax_allocation::{
    AllocationStatus, ConfirmationNumber, Decision, Invoice, PrintGate, TaxAllocation, Threshold,
    print_gate, requirement, threshold_on,
};
use chrono::NaiveDate;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn thresholds() -> Vec<Threshold> {
    [
        (date(2024, 5, 5), 2_500_000),
        (date(2025, 1, 1), 2_000_000),
        (date(2026, 1, 1), 1_000_000),
        (date(2026, 6, 1), 500_000),
    ]
    .map(|(from, amount)| Threshold { from, amount })
    .to_vec()
}

fn customer(tax_id: Option<&str>) -> Customer {
    Customer {
        name: "לקוח".to_owned(),
        kind: CardKind::Customer,
        tax_id: tax_id.map(|id| TaxId::from_source(id).unwrap()),
        address: String::new(),
        city: String::new(),
        contact: String::new(),
        phone: String::new(),
        email: String::new(),
        payment_days: 0,
        withholding: WithholdingRate::default(),
        active: true,
        vat_dealer: None,
    }
}

fn dealer() -> Customer {
    Customer {
        vat_dealer: Some(true),
        ..customer(Some("514000009"))
    }
}

fn invoice(customer: &Customer, date: NaiveDate, subtotal: i64) -> Invoice<'_> {
    Invoice {
        kind: DocumentKind::TaxInvoice,
        date,
        subtotal,
        vat: subtotal * 18 / 100,
        customer,
        book_vat_exempt: false,
    }
}

#[test]
fn only_an_amount_above_the_threshold_of_the_date_is_pending() {
    let customer = dealer();
    for (on, threshold) in [
        (date(2024, 5, 5), 2_500_000),
        (date(2024, 12, 31), 2_500_000),
        (date(2025, 1, 1), 2_000_000),
        (date(2025, 12, 31), 2_000_000),
        (date(2026, 1, 1), 1_000_000),
        (date(2026, 5, 31), 1_000_000),
        (date(2026, 6, 1), 500_000),
    ] {
        let at = requirement(&invoice(&customer, on, threshold), &thresholds());
        let above = requirement(&invoice(&customer, on, threshold + 1), &thresholds());
        assert_eq!(at, AllocationStatus::NotRequired, "{on}");
        assert_eq!(above, AllocationStatus::Pending, "{on}");
    }
    let before = invoice(&customer, date(2024, 5, 4), i64::MAX / 100);
    assert_eq!(
        requirement(&before, &thresholds()),
        AllocationStatus::NotRequired
    );
}

#[test]
fn the_threshold_is_the_latest_one_in_force() {
    let mut reversed = thresholds();
    reversed.reverse();

    assert_eq!(threshold_on(&reversed, date(2026, 5, 31)), Some(1_000_000));
    assert_eq!(threshold_on(&reversed, date(2026, 6, 1)), Some(500_000));
    assert_eq!(threshold_on(&reversed, date(2024, 5, 4)), None);
}

#[test]
fn what_needs_no_number() {
    let dealer = dealer();
    let private = customer(None);
    let exempt = Customer {
        vat_dealer: Some(false),
        ..dealer.clone()
    };
    let unsaid = Customer {
        vat_dealer: None,
        ..dealer.clone()
    };
    let base = invoice(&dealer, date(2026, 7, 1), 500_001);
    // A credit note is not a document kind; no kind but the two invoices needs a number.
    let other_kinds = DocumentKind::ALL.into_iter().filter(|kind| {
        !matches!(
            kind,
            DocumentKind::TaxInvoice | DocumentKind::InvoiceReceipt
        )
    });
    let exempted = [
        Invoice { vat: 0, ..base },
        Invoice {
            customer: &private,
            ..base
        },
        Invoice {
            book_vat_exempt: true,
            ..base
        },
        Invoice {
            customer: &exempt,
            ..base
        },
    ];

    for invoice in other_kinds
        .map(|kind| Invoice { kind, ..base })
        .chain(exempted)
    {
        assert_eq!(
            requirement(&invoice, &thresholds()),
            AllocationStatus::NotRequired,
            "{invoice:?}"
        );
    }
    let unmarked = Invoice {
        customer: &unsaid,
        ..base
    };
    assert_eq!(
        requirement(&unmarked, &thresholds()),
        AllocationStatus::NeedsDetails
    );
}

#[test]
fn a_confirmation_number_is_digits_and_prints_its_last_nine() {
    let number = ConfirmationNumber::parse(" 20260601123456789 ").unwrap();

    assert_eq!(number.as_str(), "20260601123456789");
    assert_eq!(number.short(), "123456789");
    for bad in ["12345678", "12345678a", &"1".repeat(31)] {
        assert!(ConfirmationNumber::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_gate_blocks_an_original_that_still_waits() {
    let allocation = |status, decision| TaxAllocation {
        document: 1,
        invoice_id: "a".to_owned(),
        action: None,
        status,
        confirmation_number: (status == AllocationStatus::Approved)
            .then(|| ConfirmationNumber::parse("20260601123456789").unwrap()),
        decision,
    };
    let gate = |status, decision| print_gate(Some(&allocation(status, decision)));

    assert_eq!(print_gate(None), PrintGate::Allowed);
    assert_eq!(
        gate(AllocationStatus::NotRequired, None),
        PrintGate::Allowed
    );
    assert_eq!(
        gate(AllocationStatus::Approved, None),
        PrintGate::AllowedWithNote("מספר הקצאה: 123456789".to_owned())
    );
    for status in [
        AllocationStatus::NeedsDetails,
        AllocationStatus::Pending,
        AllocationStatus::Unknown,
        AllocationStatus::Error,
        AllocationStatus::Refused,
        AllocationStatus::DecisionPending,
    ] {
        assert!(matches!(gate(status, None), PrintGate::Blocked(_)));
    }
    let sent = |decision| gate(AllocationStatus::DecisionSent, Some(decision));
    assert!(matches!(
        sent(Decision::Continue),
        PrintGate::AllowedWithNote(_)
    ));
    assert_eq!(sent(Decision::Cancel), PrintGate::Allowed);
    assert!(matches!(sent(Decision::Hearing), PrintGate::Blocked(_)));
}
