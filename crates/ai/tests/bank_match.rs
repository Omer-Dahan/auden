//! Smart bank matching on a demo book, against a provider that answers in the test.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use auden_ai::actions::ACTIONS;
use auden_ai::actions::bank_match::{
    Gathered, Proposal, Rejected, Run, Scope, Source, apply, preview, propose,
};
use auden_ai::{
    AiError, Endpoint, Gate, HttpRequest, HttpResponse, Masker, Transport, TransportError,
};
use auden_core::account::{Account, AccountType, Side};
use auden_core::bank::StatementEntry;
use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_core::customer::{CardKind, Customer};
use auden_core::journal::{EntryStatus, JournalEntry, JournalLine};
use auden_store::{BankAccount, BookDb, BusinessDb};
use chrono::NaiveDate;
use serde_json::{Value, json};
use tempfile::TempDir;

const BANK: u32 = 120;
const SALES: u32 = 700;
const FEES: u32 = 800;
const ACCOUNT: BankAccount = BankAccount {
    bank: 12,
    branch: 600,
    number: 123_456,
};
const SCOPE: Scope = Scope {
    account: ACCOUNT,
    window: 30,
    fee_account: Some(FEES),
    max_fee: 2_000,
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
}

struct Demo {
    _dir: TempDir,
    registry: BusinessDb,
    number: BusinessNumber,
    book: BookDb,
    entries: u32,
}

impl Demo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let registry = BusinessDb::open(dir.path().join("auden.db")).unwrap();
        let number: BusinessNumber = "514000009".parse().unwrap();
        registry
            .add_business(&Business {
                name: "משרד הדגמה".to_owned(),
                number: number.clone(),
                kind: BusinessType::Company,
                address: String::new(),
                phone: String::new(),
                email: String::new(),
                start_year: None,
                active: true,
                vat_status: VatStatus::Liable,
            })
            .unwrap();
        let book = registry.open_book(&number).unwrap();
        for (code, kind) in [
            (BANK, AccountType::Asset),
            (SALES, AccountType::Income),
            (FEES, AccountType::Expense),
        ] {
            book.add_account(&Account {
                code,
                name: format!("חשבון {code}"),
                side: kind.normal_side(),
                kind,
                sort_code: None,
                vat_code: None,
                report_section: String::new(),
            })
            .unwrap();
        }
        book.open_bank_account(ACCOUNT, BANK, "").unwrap();
        for name in ["נגריית אלון", "דפוס הגליל", "מאפיית שקד"] {
            book.add_customer(&Customer {
                name: name.to_owned(),
                kind: CardKind::Customer,
                tax_id: None,
                address: String::new(),
                city: String::new(),
                contact: String::new(),
                phone: String::new(),
                email: String::new(),
                payment_days: 30,
                withholding: Default::default(),
                active: true,
                vat_dealer: None,
            })
            .unwrap();
        }
        Self {
            _dir: dir,
            registry,
            number,
            book,
            entries: 0,
        }
    }

    fn receive(&mut self, day: u32, amount: i64, description: &str) {
        self.entries += 1;
        let line = |account, side| JournalLine {
            project: None,
            account,
            side,
            amount,
            value_date: None,
            second_reference: None,
            sort_code: None,
        };
        self.book
            .post_entry(&JournalEntry {
                date: date(day),
                reference: "תקבול".to_owned(),
                number: self.entries,
                description: description.to_owned(),
                status: EntryStatus::Open,
                lines: vec![line(BANK, Side::Debit), line(SALES, Side::Credit)],
            })
            .unwrap();
    }

    fn row(&self, day: u32, amount: i64, description: &str) -> i64 {
        self.book
            .add_statement_row(
                ACCOUNT,
                &StatementEntry {
                    value_date: date(day),
                    reference: String::new(),
                    description: description.to_owned(),
                    amount,
                },
            )
            .unwrap()
    }

    /// Two lines in one row, two rows for one line, and a fee: one answer each.
    fn settled_by_code() -> Self {
        let mut demo = Self::new();
        demo.receive(9, 10_000, "נגריית אלון");
        demo.receive(9, 20_000, "נגריית אלון");
        demo.row(10, 30_000, "העברה נגריית אלון");
        demo.receive(15, 65_000, "דפוס הגליל");
        demo.row(15, 23_100, "שיק דפוס הגליל");
        demo.row(16, 41_900, "שיק דפוס הגליל");
        demo.receive(20, 100_000, "מאפיית שקד");
        demo.row(21, 98_700, "סליקה מאפיית שקד");
        demo
    }

    /// And a row that two lines could explain.
    fn with_a_choice() -> (Self, i64) {
        let mut demo = Self::settled_by_code();
        demo.receive(11, 55_500, "");
        demo.receive(1, 55_500, "");
        let row = demo.row(12, 55_500, "העברה");
        (demo, row)
    }

    fn gather(&self) -> (Masker, Gathered) {
        let masker = Masker::new(&self.registry, &self.book).unwrap();
        let gathered = (ACTIONS[0].gather)(&self.book, &masker, &SCOPE).unwrap();
        (masker, gathered)
    }

    fn propose(&self, answer: fn(&Value) -> Value) -> (Run, usize) {
        let sent = Arc::new(Mutex::new(0));
        let run = propose(&self.registry, &self.book, &self.number, &SCOPE, || {
            Ok(Gate::with_transport(
                Endpoint::parse("http://127.0.0.1:1/v1")?,
                "demo",
                None,
                Box::new(Model(answer, Arc::clone(&sent))),
            ))
        })
        .unwrap();
        let count = *sent.lock().unwrap();
        (run, count)
    }
}

/// Answers from the question it was asked.
struct Model(fn(&Value) -> Value, Arc<Mutex<usize>>);

impl Transport for Model {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        *self.1.lock().unwrap() += 1;
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        let text = body["messages"][1]["content"].as_str().unwrap();
        let picks = (self.0)(&serde_json::from_str(text).unwrap());
        let reply = json!({
            "choices": [{ "message": { "content": picks.to_string() }, "finish_reason": "stop" }],
            "usage": { "prompt_tokens": 700, "completion_tokens": 40 },
        });
        Ok(HttpResponse {
            status: 200,
            body: reply.to_string().into_bytes(),
        })
    }
}

fn first_candidate(question: &Value) -> Value {
    json!([{
        "row": question[0]["row"],
        "candidate": question[0]["candidates"][0]["candidate"],
        "why": "התאריך הקרוב",
    }])
}

#[test]
fn unambiguous_candidates_are_proposed_without_the_provider() {
    let demo = Demo::settled_by_code();
    let run = propose(&demo.registry, &demo.book, &demo.number, &SCOPE, || {
        Err(AiError::NotConfigured)
    })
    .unwrap();
    let proposals = &run.checked.proposals;
    assert_eq!(proposals.len(), 3);
    assert!(proposals.iter().all(|p| p.source == Source::Code));
    assert_eq!(run.tokens.requests, 0);
    assert!(demo.registry.ai_log(None).unwrap().is_empty());
    assert_eq!(
        preview(&demo.registry, &demo.book, &SCOPE, "demo").unwrap(),
        None
    );
    // The fee changes a balance, so it always waits for approval.
    let unasked: Vec<i64> = proposals
        .iter()
        .filter(|p| p.may_save_unasked())
        .map(|p| p.candidate.fee)
        .collect();
    assert_eq!(unasked, [0, 0]);
    assert!(proposals.iter().any(|p| p.candidate.fee == 1_300));
}

#[test]
fn the_model_picks_among_candidates_and_the_run_is_counted() {
    let (demo, row) = Demo::with_a_choice();
    let (run, requests) = demo.propose(first_candidate);
    assert_eq!(requests, 1);
    assert_eq!(run.checked.rejected, []);
    assert_eq!(run.checked.proposals.len(), 4);
    let picked = &run.checked.proposals[3];
    assert_eq!(picked.source, Source::Model);
    assert_eq!(picked.candidate.rows, [row]);
    assert_eq!(picked.why, "התאריך הקרוב");
    // The nearer date.
    assert_eq!(
        run.gathered.lines[&picked.candidate.lines[0]].date,
        date(11)
    );
    assert_eq!((run.tokens.input, run.tokens.output), (700, 40));
    let log = demo.registry.ai_log(None).unwrap();
    assert_eq!((log.len(), log[0].tokens), (1, 740));
    assert!(!log[0].body.as_ref().unwrap().contains("אלון"));
}

#[test]
fn a_hallucinated_id_is_rejected() {
    let (demo, _) = Demo::with_a_choice();
    let (run, _) = demo.propose(|question| {
        json!([
            { "row": question[0]["row"], "candidate": "[[C0]]", "why": "" },
            { "row": "[[B0]]", "candidate": question[0]["candidates"][0]["candidate"] },
        ])
    });
    assert_eq!(
        run.checked.rejected,
        [Rejected::UnknownCandidate, Rejected::UnknownRow]
    );
    assert!(
        run.checked
            .proposals
            .iter()
            .all(|p| p.source == Source::Code)
    );
}

#[test]
fn a_sum_that_does_not_balance_is_rejected() {
    let (demo, _) = Demo::with_a_choice();
    let (mut masker, mut gathered) = demo.gather();
    let mut outbound = masker.start("s", &[]);
    masker.add_facts(&mut outbound, &gathered.facts());
    let body = outbound.preview("demo");
    let question: Value =
        serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    for candidate in &mut gathered.candidates {
        candidate.fee += 1;
    }
    let checked = (ACTIONS[0].check)(&gathered, &masker, &first_candidate(&question));
    assert_eq!(checked.rejected, [Rejected::Unbalanced]);
    assert_eq!(checked.proposals, []);
}

#[test]
fn approval_saves_only_the_selected_balanced_groups() {
    let demo = Demo::settled_by_code();
    let (run, _) = demo.propose(first_candidate);
    let mut proposals: Vec<Proposal> = run.checked.proposals;
    let at = |fee: i64, rows: usize, proposals: &[Proposal]| {
        proposals
            .iter()
            .position(|p| p.candidate.fee == fee && p.candidate.rows.len() == rows)
            .unwrap()
    };
    let two_lines = proposals
        .iter()
        .position(|p| p.candidate.lines.len() == 2)
        .unwrap();
    let fee = at(1_300, 1, &proposals);
    let two_rows = at(0, 2, &proposals);
    // A selected group that no longer balances is refused by the store.
    proposals[two_rows].candidate.rows.truncate(1);

    let selected = BTreeSet::from([two_lines, two_rows]);
    let results = apply(&demo.book, &SCOPE, &proposals, &selected, "dana");
    let saved: Vec<usize> = results
        .iter()
        .filter(|(_, result)| result.is_ok())
        .map(|(at, _)| *at)
        .collect();
    assert_eq!(saved, [two_lines]);
    let groups = demo.book.bank_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].fee_entry, None);

    let results = apply(&demo.book, &SCOPE, &proposals, &[fee].into(), "dana");
    assert!(results[0].1.is_ok(), "{results:?}");
    assert!(demo.book.bank_groups().unwrap()[1].fee_entry.is_some());
}

#[test]
fn the_search_stops_at_its_bounds() {
    let mut demo = Demo::new();
    for _ in 0..7 {
        demo.receive(2, 100, "");
    }
    demo.row(2, 700, "");
    assert!(demo.gather().1.candidates.is_empty());
    demo.row(2, 600, "");
    let (_, gathered) = demo.gather();
    assert!(gathered.candidates.iter().all(|c| c.lines.len() == 6));
    // Seven ways to leave one line out, and all are reported.
    assert_eq!(gathered.candidates.len(), 7);
    assert!(gathered.certain.is_empty());
}
