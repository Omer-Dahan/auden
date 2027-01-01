//! Smart bank matching (`bank-match`). The code finds the combinations that add up, proposes
//! the ones that leave no choice by itself, and asks the model to pick among the rest by id.
//! The model never gives an amount, and what it picks is checked again.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use auden_core::bank_match::{Bounds, Item, MAX_CANDIDATES, MAX_ITEMS, combinations};
use auden_core::bank_recon::{BookLineId, StatementItem};
use auden_core::business::BusinessNumber;
use auden_store::{
    AiSend, Approval, BankAccount, BookDb, BusinessDb, NewBankGroup, OpenBookLine, Signature,
    StoreError,
};
use serde_json::Value;

use super::ACTIONS;
use crate::facts::{Facts, RefKind};
use crate::gate::{AiError, Gate, Reply};
use crate::mask::{Masker, Outbound, Target, ToolSpec};
use crate::tool_loop::{Observer, ToolHost, run_observed};

pub const ID: &str = "bank-match";
/// Undecided rows sent in one run.
pub const MAX_ROWS: usize = 60;
/// Matches saved without approval in one run.
pub const MAX_AUTO: usize = 50;
const REASON: &str = "חיפוש התאמות (bank-match)";

const NO_ARGUMENTS: &str = r#"{"type":"object","properties":{},"additionalProperties":false}"#;

pub const TOOLS: [ToolSpec; 3] = [
    ToolSpec {
        name: "bank_open_lines",
        description: "The statement rows that still need a decision.",
        parameters: NO_ARGUMENTS,
    },
    ToolSpec {
        name: "bank_candidates",
        description: "The candidates of one statement row.",
        parameters: r#"{"type":"object","properties":{"row":{"type":"string","description":"a row token"}},"required":["row"],"additionalProperties":false}"#,
    },
    ToolSpec {
        name: "open_documents",
        description: "The documents one party has not paid yet.",
        parameters: r#"{"type":"object","properties":{"party":{"type":"string","description":"a party token"}},"required":["party"],"additionalProperties":false}"#,
    },
];

/// What a run is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub account: BankAccount,
    /// The most days between the single item and each item of the other side.
    pub window: u32,
    /// Where a bank fee is charged. Without it no fee combination is searched.
    pub fee_account: Option<u32>,
    /// The largest difference taken for a fee, in agorot.
    pub max_fee: i64,
}

/// Rows and book lines that add up, one side holding a single item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub rows: Vec<i64>,
    pub lines: Vec<BookLineId>,
    /// Book lines less statement rows, zero without a fee.
    pub fee: i64,
}

impl Candidate {
    fn overlaps(&self, other: &Self) -> bool {
        self.rows.iter().any(|row| other.rows.contains(row))
            || self.lines.iter().any(|line| other.lines.contains(line))
    }
}

pub struct Gathered {
    pub scope: Scope,
    pub rows: BTreeMap<i64, StatementItem>,
    pub lines: BTreeMap<BookLineId, OpenBookLine>,
    /// The card each row or line is about, where that is known.
    pub row_party: BTreeMap<i64, i64>,
    pub line_party: BTreeMap<BookLineId, i64>,
    pub candidates: Vec<Candidate>,
    /// Candidates with the same party and no rival, proposed without asking anyone.
    pub certain: Vec<usize>,
    /// The rows the model is asked about, each with its candidates.
    pub undecided: BTreeMap<i64, Vec<usize>>,
    /// Rows with candidates that did not fit in [`MAX_ROWS`].
    pub left_out: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The only possible combination, found by the code.
    Code,
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub candidate: Candidate,
    pub source: Source,
    /// The model's words with the names put back, empty for [`Source::Code`].
    pub why: String,
}

impl Proposal {
    /// Only a match that changes no balance and left no choice may be saved unasked.
    pub fn may_save_unasked(&self) -> bool {
        self.source == Source::Code && self.candidate.fee == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Rejected {
    #[error("שורה שלא נשלחה")]
    UnknownRow,
    #[error("מועמד שלא נשלח")]
    UnknownCandidate,
    #[error("המועמד שייך לשורה אחרת")]
    WrongRow,
    #[error("שורה או תנועה כבר מופיעות בהצעה אחרת")]
    Overlap,
    #[error("הסכומים אינם מתאזנים")]
    Unbalanced,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub proposals: Vec<Proposal>,
    pub rejected: Vec<Rejected>,
}

pub fn gather(book: &BookDb, masker: &Masker, scope: &Scope) -> Result<Gathered, StoreError> {
    let open = book.bank_open_items(scope.account)?;
    let row_party = open
        .rows
        .iter()
        .filter_map(|row| {
            let text = format!("{} {}", row.description, row.reference);
            Some((row.id, masker.card_in(&text)?))
        })
        .collect();
    let line_party = open
        .lines
        .iter()
        .filter_map(|open| {
            let party = open
                .party
                .or_else(|| masker.card_in(&open.line.description));
            Some((open.line.id, party?))
        })
        .collect();

    let rows: Vec<&StatementItem> = open.rows.iter().filter(|row| row.amount != 0).collect();
    let max_fee = match scope.fee_account {
        Some(_) if !book.single_entry() => scope.max_fee.max(0),
        _ => 0,
    };
    let mut candidates = Vec::new();
    // Whether the search around each row and line saw everything.
    let mut partial_rows = BTreeSet::new();
    let mut partial_lines = BTreeSet::new();

    let line_items: Vec<Item> = open
        .lines
        .iter()
        .map(|open| Item {
            date: open.date,
            amount: open.line.amount,
        })
        .collect();
    let bounds = |min_items| Bounds {
        min_items,
        max_items: MAX_ITEMS,
        window: scope.window,
    };
    // One row against one or more lines.
    for row in &rows {
        let sums = (row.amount, row.amount.saturating_add(max_fee));
        let found = combinations(row.date, row.amount, sums, &line_items, bounds(1));
        if !found.complete {
            partial_rows.insert(row.id);
        }
        // An exact sum leaves no reason to suppose a fee.
        let exact = found.combinations.iter().any(|c| c.sum == row.amount);
        for combination in found.combinations {
            if exact && combination.sum != row.amount {
                continue;
            }
            candidates.push(Candidate {
                rows: vec![row.id],
                lines: combination
                    .items
                    .iter()
                    .map(|&index| open.lines[index].line.id)
                    .collect(),
                fee: combination.sum - row.amount,
            });
        }
    }
    // Two or more rows against one line.
    let row_items: Vec<Item> = rows
        .iter()
        .map(|row| Item {
            date: row.date,
            amount: row.amount,
        })
        .collect();
    for line in &open.lines {
        let amount = line.line.amount;
        let sums = (amount.saturating_sub(max_fee), amount);
        let found = combinations(line.date, amount, sums, &row_items, bounds(2));
        if !found.complete {
            partial_lines.insert(line.line.id);
        }
        let exact = found.combinations.iter().any(|c| c.sum == amount);
        for combination in found.combinations {
            if exact && combination.sum != amount {
                continue;
            }
            candidates.push(Candidate {
                rows: combination
                    .items
                    .iter()
                    .map(|&index| rows[index].id)
                    .collect(),
                lines: vec![line.line.id],
                fee: amount - combination.sum,
            });
        }
    }

    let mut gathered = Gathered {
        scope: *scope,
        rows: open.rows.iter().map(|row| (row.id, row.clone())).collect(),
        lines: open
            .lines
            .iter()
            .map(|open| (open.line.id, open.clone()))
            .collect(),
        row_party,
        line_party,
        candidates,
        certain: Vec::new(),
        undecided: BTreeMap::new(),
        left_out: 0,
    };
    gathered.certain = (0..gathered.candidates.len())
        .filter(|&at| {
            let candidate = &gathered.candidates[at];
            candidate.rows.iter().all(|row| !partial_rows.contains(row))
                && candidate
                    .lines
                    .iter()
                    .all(|line| !partial_lines.contains(line))
                && gathered.same_party(candidate)
                && gathered
                    .candidates
                    .iter()
                    .enumerate()
                    .all(|(other, rival)| other == at || !rival.overlaps(candidate))
        })
        .collect();
    let mut undecided: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (at, candidate) in gathered.candidates.iter().enumerate() {
        let taken = gathered
            .certain
            .iter()
            .any(|&sure| gathered.candidates[sure].overlaps(candidate));
        if !taken && let Some(&row) = candidate.rows.iter().min() {
            let of_row = undecided.entry(row).or_default();
            if of_row.len() < MAX_CANDIDATES {
                of_row.push(at);
            }
        }
    }
    gathered.left_out = undecided.len().saturating_sub(MAX_ROWS);
    gathered.undecided = undecided.into_iter().take(MAX_ROWS).collect();
    Ok(gathered)
}

impl Gathered {
    fn same_party(&self, candidate: &Candidate) -> bool {
        let mut parties = candidate
            .rows
            .iter()
            .map(|row| self.row_party.get(row))
            .chain(candidate.lines.iter().map(|line| self.line_party.get(line)));
        let Some(Some(first)) = parties.next() else {
            return false;
        };
        parties.all(|party| party == Some(first))
    }

    /// Whether the candidate still adds up, with a fee only where one may be.
    fn balanced(&self, candidate: &Candidate) -> bool {
        let rows: Option<i128> = candidate
            .rows
            .iter()
            .map(|id| Some(i128::from(self.rows.get(id)?.amount)))
            .sum();
        let lines: Option<i128> = candidate
            .lines
            .iter()
            .map(|id| Some(i128::from(self.lines.get(id)?.line.amount)))
            .sum();
        let (Some(rows), Some(lines)) = (rows, lines) else {
            return false;
        };
        let fee = lines - rows;
        fee == i128::from(candidate.fee)
            && (fee == 0
                || (self.scope.fee_account.is_some()
                    && fee > 0
                    && fee <= i128::from(self.scope.max_fee)))
    }

    fn certain_proposals(&self) -> Vec<Proposal> {
        self.certain
            .iter()
            .map(|&at| Proposal {
                candidate: self.candidates[at].clone(),
                source: Source::Code,
                why: String::new(),
            })
            .collect()
    }

    fn party(&self, party: Option<&i64>) -> Facts {
        party.map_or(Facts::Label("לא ידוע"), |&card| Facts::Party(card))
    }

    fn row_facts(&self, id: i64) -> Vec<(&'static str, Facts)> {
        let Some(row) = self.rows.get(&id) else {
            return Vec::new();
        };
        vec![
            ("row", Facts::Ref(RefKind::BankRow, id)),
            ("date", Facts::Date(row.date)),
            ("amount", Facts::Money(row.amount)),
            (
                "text",
                Facts::Free(format!("{} {}", row.description, row.reference)),
            ),
            ("party", self.party(self.row_party.get(&id))),
        ]
    }

    fn line_facts(&self, id: BookLineId) -> Facts {
        let Some(open) = self.lines.get(&id) else {
            return Facts::Label("");
        };
        Facts::Record(vec![
            ("date", Facts::Date(open.date)),
            ("amount", Facts::Money(open.line.amount)),
            ("text", Facts::Free(open.line.description.clone())),
            ("party", self.party(self.line_party.get(&id))),
        ])
    }

    fn candidate_facts(&self, at: usize) -> Facts {
        let candidate = &self.candidates[at];
        let mut fields = vec![
            ("candidate", Facts::Ref(RefKind::Candidate, at as i64)),
            (
                "lines",
                Facts::List(
                    candidate
                        .lines
                        .iter()
                        .map(|&line| self.line_facts(line))
                        .collect(),
                ),
            ),
        ];
        if candidate.rows.len() > 1 {
            let rows = candidate.rows.iter();
            fields.push((
                "rows",
                Facts::List(
                    rows.map(|&row| Facts::Record(self.row_facts(row)))
                        .collect(),
                ),
            ));
        }
        if candidate.fee != 0 {
            fields.push(("fee", Facts::Money(candidate.fee)));
        }
        Facts::Record(fields)
    }

    fn candidates_facts(&self, row: i64) -> Facts {
        let of_row = self.undecided.get(&row).into_iter().flatten();
        Facts::List(of_row.map(|&at| self.candidate_facts(at)).collect())
    }

    /// The question: every undecided row with its candidates.
    pub fn facts(&self) -> Facts {
        Facts::List(
            self.undecided
                .keys()
                .map(|&row| {
                    let mut fields = self.row_facts(row);
                    fields.push(("candidates", self.candidates_facts(row)));
                    Facts::Record(fields)
                })
                .collect(),
        )
    }
}

/// Takes the model's picks: `[{"row", "candidate", "why"}]` of tokens that were sent. A pick
/// that fails is dropped with its reason and the rest stand.
pub fn check(gathered: &Gathered, masker: &Masker, reply: &Value) -> Checked {
    let mut checked = Checked::default();
    let mut taken: Vec<Candidate> = gathered
        .certain
        .iter()
        .map(|&at| gathered.candidates[at].clone())
        .collect();
    for pick in reply.as_array().into_iter().flatten() {
        let text = |key: &str| pick.get(key).and_then(Value::as_str).unwrap_or_default();
        if text("candidate") == "none" {
            continue;
        }
        let candidate = match picked(gathered, masker, text("row"), text("candidate")) {
            Ok(candidate) => candidate,
            Err(reason) => {
                checked.rejected.push(reason);
                continue;
            }
        };
        if taken.iter().any(|other| other.overlaps(candidate)) {
            checked.rejected.push(Rejected::Overlap);
            continue;
        }
        if !gathered.balanced(candidate) {
            checked.rejected.push(Rejected::Unbalanced);
            continue;
        }
        taken.push(candidate.clone());
        let why = masker.restore(text("why"));
        checked.proposals.push(Proposal {
            candidate: candidate.clone(),
            source: Source::Model,
            why: if why.unknown { String::new() } else { why.text },
        });
    }
    checked
}

fn picked<'a>(
    gathered: &'a Gathered,
    masker: &Masker,
    row: &str,
    candidate: &str,
) -> Result<&'a Candidate, Rejected> {
    let Some(Target::Ref(RefKind::BankRow, row)) = masker.resolve(row) else {
        return Err(Rejected::UnknownRow);
    };
    let of_row = gathered.undecided.get(&row).ok_or(Rejected::UnknownRow)?;
    let Some(Target::Ref(RefKind::Candidate, at)) = masker.resolve(candidate) else {
        return Err(Rejected::UnknownCandidate);
    };
    let at = usize::try_from(at).map_err(|_| Rejected::UnknownCandidate)?;
    if !of_row.contains(&at) {
        return Err(Rejected::WrongRow);
    }
    Ok(&gathered.candidates[at])
}

struct Host<'a> {
    book: &'a BookDb,
    gathered: &'a Gathered,
}

impl ToolHost for Host<'_> {
    fn call(
        &mut self,
        name: &str,
        arguments: &Value,
        masker: &Masker,
    ) -> Result<Facts, &'static str> {
        const UNKNOWN: &str = "אסימון לא מוכר";
        let target = |key: &str| {
            let token = arguments.get(key).and_then(Value::as_str);
            token.and_then(|token| masker.resolve(token))
        };
        match name {
            "bank_open_lines" => Ok(Facts::List(
                self.gathered
                    .undecided
                    .keys()
                    .map(|&row| Facts::Record(self.gathered.row_facts(row)))
                    .collect(),
            )),
            "bank_candidates" => match target("row") {
                Some(Target::Ref(RefKind::BankRow, row)) => Ok(self.gathered.candidates_facts(row)),
                _ => Err(UNKNOWN),
            },
            "open_documents" => {
                let Some(Target::Party(card)) = target("party") else {
                    return Err(UNKNOWN);
                };
                let documents = self.book.open_documents(card).map_err(|_| "הקריאה נכשלה")?;
                Ok(Facts::List(
                    documents
                        .into_iter()
                        .take(MAX_ROWS)
                        .map(|document| {
                            Facts::Record(vec![
                                ("kind", Facts::Label(document.kind.label())),
                                ("date", Facts::Date(document.date)),
                                ("total", Facts::Money(document.total)),
                                ("balance", Facts::Money(document.balance)),
                            ])
                        })
                        .collect(),
                ))
            }
            _ => Err("כלי לא מוכר"),
        }
    }
}

/// The tokens a run cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub requests: u32,
    /// The provider did not count some request, so its size was used.
    pub estimated: bool,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input + self.output
    }
}

/// Lets a screen follow a run from another thread and stop it. A request that has left is not
/// recalled: its answer is dropped.
#[derive(Debug, Default)]
pub struct Control {
    stop: AtomicBool,
    stage: AtomicU8,
}

/// What a run is doing, in the order it happens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Gathering,
    Asking,
    Checking,
}

impl Control {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn stage(&self) -> Stage {
        match self.stage.load(Ordering::SeqCst) {
            0 => Stage::Gathering,
            1 => Stage::Asking,
            _ => Stage::Checking,
        }
    }

    pub fn reach(&self, stage: Stage) {
        self.stage.store(stage as u8, Ordering::SeqCst);
    }
}

/// Counts and logs every request, and holds the run to its caps.
struct Log<'a> {
    registry: &'a BusinessDb,
    number: &'a BusinessNumber,
    server: String,
    model: String,
    run_cap: u64,
    month_cap: u64,
    tokens: Tokens,
    control: &'a Control,
}

impl Observer for Log<'_> {
    fn before(&mut self) -> Result<(), AiError> {
        if self.control.stopped() {
            return Err(AiError::Stopped);
        }
        self.control.reach(Stage::Asking);
        if self.tokens.total() >= self.run_cap {
            return Err(AiError::RunCap);
        }
        if self.registry.ai_tokens_this_month()? >= self.month_cap {
            return Err(AiError::MonthCap);
        }
        Ok(())
    }

    fn after(
        &mut self,
        request: &Outbound,
        result: &Result<Reply, AiError>,
    ) -> Result<(), AiError> {
        // A blocked body holds the value that blocked it, so it is not kept.
        let body = match result {
            Err(AiError::Blocked(_)) => String::new(),
            _ => request.preview(&self.model).to_string(),
        };
        let (mut input, mut output) = (0, 0);
        if let Ok(reply) = result {
            self.tokens.requests += 1;
            if let Some(usage) = reply.usage() {
                (input, output) = (usage.input, usage.output);
            } else {
                // Roughly four bytes to a token.
                input = (body.len() / 4) as u64;
                output = (reply.content().unwrap_or_default().len() / 4) as u64;
                self.tokens.estimated = true;
            }
        }
        self.tokens.input += input;
        self.tokens.output += output;
        let outcome = match result {
            Ok(_) => "ok".to_owned(),
            Err(AiError::Blocked(_)) => "blocked".to_owned(),
            Err(error) => error.to_string(),
        };
        self.registry.record_ai_send(&AiSend {
            business: Some(self.number),
            action: ID,
            server: &self.server,
            model: &self.model,
            bytes: body.len() as u64,
            tokens: input + output,
            outcome: &outcome,
            body: &body,
        })?;
        Ok(())
    }
}

/// The request of a run, or `None` when there is nothing to ask.
fn question(masker: &mut Masker, gathered: &Gathered) -> Option<Outbound> {
    if gathered.undecided.is_empty() {
        return None;
    }
    let action = &ACTIONS[0];
    let mut outbound = masker.start(action.prompt, action.tools);
    masker.add_facts(&mut outbound, &gathered.facts());
    Some(outbound)
}

/// What a run would send to `model`, without sending or logging anything.
pub fn preview(
    registry: &BusinessDb,
    book: &BookDb,
    scope: &Scope,
    model: &str,
) -> Result<Option<Value>, StoreError> {
    let mut masker = Masker::new(registry, book)?;
    let gathered = (ACTIONS[0].gather)(book, &masker, scope)?;
    Ok(question(&mut masker, &gathered).map(|outbound| outbound.preview(model)))
}

pub struct Run {
    pub gathered: Gathered,
    pub checked: Checked,
    pub tokens: Tokens,
    /// Why the model's answer is missing, when a limit of the tool loop stopped it.
    pub stopped: bool,
}

/// Gathers, asks the model about what is undecided, and checks the answer. Nothing is saved.
/// `gate` is called only when there is something to ask, so a book with no open choice needs
/// neither a server nor consent.
pub fn propose(
    registry: &BusinessDb,
    book: &BookDb,
    number: &BusinessNumber,
    scope: &Scope,
    gate: impl FnOnce() -> Result<Gate, AiError>,
) -> Result<Run, AiError> {
    let control = Control::default();
    let (run, failed) = propose_watched(registry, book, number, scope, gate, &control)?;
    failed.map_or(Ok(run), Err)
}

/// [`propose`] for a screen: when the model cannot be asked or does not answer, what the code
/// found by itself is still returned, beside the reason.
pub fn propose_watched(
    registry: &BusinessDb,
    book: &BookDb,
    number: &BusinessNumber,
    scope: &Scope,
    gate: impl FnOnce() -> Result<Gate, AiError>,
    control: &Control,
) -> Result<(Run, Option<AiError>), AiError> {
    let action = &ACTIONS[0];
    let mut masker = Masker::new(registry, book)?;
    let gathered = (action.gather)(book, &masker, scope)?;
    let mut run = Run {
        checked: Checked {
            proposals: gathered.certain_proposals(),
            rejected: Vec::new(),
        },
        gathered,
        tokens: Tokens::default(),
        stopped: false,
    };
    let Some(outbound) = question(&mut masker, &run.gathered) else {
        return Ok((run, None));
    };
    let failed = ask(
        registry,
        book,
        number,
        &mut masker,
        outbound,
        gate,
        control,
        &mut run,
    )
    .err();
    Ok((run, failed))
}

#[allow(clippy::too_many_arguments)]
fn ask(
    registry: &BusinessDb,
    book: &BookDb,
    number: &BusinessNumber,
    masker: &mut Masker,
    outbound: Outbound,
    gate: impl FnOnce() -> Result<Gate, AiError>,
    control: &Control,
    run: &mut Run,
) -> Result<(), AiError> {
    let gate = gate()?;
    let settings = registry.ai_settings()?;
    let mut log = Log {
        registry,
        number,
        server: settings.server,
        model: settings.model,
        run_cap: u64::from(settings.run_tokens),
        month_cap: u64::from(settings.month_tokens),
        tokens: run.tokens,
        control,
    };
    let mut host = Host {
        book,
        gathered: &run.gathered,
    };
    let outcome = run_observed(&gate, masker, outbound, &mut host, &mut log);
    run.tokens = log.tokens;
    let outcome = outcome?;
    if control.stopped() {
        return Err(AiError::Stopped);
    }
    control.reach(Stage::Checking);
    match outcome.text {
        Some(text) => {
            let reply = json_array(&text).ok_or(AiError::BadReply)?;
            let picks = (ACTIONS[0].check)(&run.gathered, masker, &reply);
            run.checked.proposals.extend(picks.proposals);
            run.checked.rejected = picks.rejected;
        }
        None => run.stopped = true,
    }
    Ok(())
}

/// What the screen shows before a first send: each row as it is here and as it would leave.
pub struct Preview {
    /// What the code found by itself, with no request.
    pub local: Vec<Proposal>,
    pub gathered: Gathered,
    /// Each text of a row or a book line as it is here, and what is sent for it. Card names
    /// stand in « » where a random code is sent.
    pub texts: Vec<(String, String)>,
}

pub fn prepare(registry: &BusinessDb, book: &BookDb, scope: &Scope) -> Result<Preview, StoreError> {
    let mut masker = Masker::new(registry, book)?;
    let gathered = (ACTIONS[0].gather)(book, &masker, scope)?;
    let mut texts = Vec::new();
    if let Some(outbound) = question(&mut masker, &gathered) {
        let request = outbound.preview("");
        let sent = request["messages"][1]["content"]
            .as_str()
            .and_then(|content| serde_json::from_str::<Value>(content).ok())
            .unwrap_or_default();
        let mut add = |original: &str, entry: &Value| {
            let text = entry["text"].as_str().unwrap_or_default();
            let pair = (original.trim().to_owned(), named(&masker, text));
            if !texts.contains(&pair) {
                texts.push(pair);
            }
        };
        for entry in sent.as_array().into_iter().flatten() {
            let token =
                |value: &Value, key: &str| value[key].as_str().and_then(|t| masker.resolve(t));
            let Some(Target::Ref(RefKind::BankRow, id)) = token(entry, "row") else {
                continue;
            };
            let Some(row) = gathered.rows.get(&id) else {
                continue;
            };
            add(&format!("{} {}", row.description, row.reference), entry);
            for candidate in entry["candidates"].as_array().into_iter().flatten() {
                let Some(Target::Ref(RefKind::Candidate, at)) = token(candidate, "candidate")
                else {
                    continue;
                };
                let found = usize::try_from(at)
                    .ok()
                    .and_then(|at| gathered.candidates.get(at));
                let lines = found.into_iter().flat_map(|c| &c.lines);
                let sent_lines = candidate["lines"].as_array().into_iter().flatten();
                for (line, entry) in lines.zip(sent_lines) {
                    if let Some(open) = gathered.lines.get(line) {
                        add(&open.line.description, entry);
                    }
                }
            }
        }
    }
    Ok(Preview {
        local: gathered.certain_proposals(),
        gathered,
        texts,
    })
}

/// The masked text with each party's token shown as the name it stands for.
fn named(masker: &Masker, sent: &str) -> String {
    sent.split(' ')
        .map(|word| match masker.resolve(word) {
            Some(Target::Party(_)) => format!("«{}»", masker.restore(word).text),
            _ => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The array in a reply, which models like to wrap in prose or a code fence.
fn json_array(text: &str) -> Option<Value> {
    let start = text
        .find("[{")
        .or_else(|| text.find("[]"))
        .or_else(|| text.find('['))?;
    let end = text.rfind(']')?;
    let value: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    value.is_array().then_some(value)
}

/// Whether the business switched this action to save unambiguous matches by itself.
pub fn saves_unasked(registry: &BusinessDb, number: &BusinessNumber) -> Result<bool, StoreError> {
    let choices = registry.ai_book(number)?;
    Ok(choices.approval == Approval::Auto && choices.auto_actions.iter().any(|a| a == ID))
}

/// A match that was written, by the number the store gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Line(i64),
    Group(i64),
}

/// Saves the proposals at `selected`, and no other. Each is its own transaction and is checked
/// again by the store, so one that fails leaves the others saved.
pub fn apply(
    book: &BookDb,
    scope: &Scope,
    proposals: &[Proposal],
    selected: &BTreeSet<usize>,
    user: &str,
) -> Vec<(usize, Result<Saved, StoreError>)> {
    selected
        .iter()
        .filter_map(|&at| {
            let candidate = &proposals.get(at)?.candidate;
            Some((at, save(book, scope, candidate, user)))
        })
        .collect()
}

/// Takes back what a run saved. Each is its own transaction, like in [`apply`].
pub fn undo(book: &BookDb, saved: &[Saved], user: &str) -> Vec<(Saved, Result<(), StoreError>)> {
    saved
        .iter()
        .map(|&one| {
            let result = match one {
                Saved::Line(id) => book.unmatch_bank_line(id, user, REASON),
                Saved::Group(id) => book.undo_bank_group(
                    id,
                    Signature {
                        user,
                        reason: REASON,
                    },
                ),
            };
            (one, result)
        })
        .collect()
}

fn save(
    book: &BookDb,
    scope: &Scope,
    candidate: &Candidate,
    user: &str,
) -> Result<Saved, StoreError> {
    if let ([row], [line], 0) = (&candidate.rows[..], &candidate.lines[..], candidate.fee) {
        let id = book.match_bank_line(scope.account, *line, *row, scope.window, user)?;
        return Ok(Saved::Line(id));
    }
    let group = NewBankGroup {
        account: scope.account,
        book_lines: candidate.lines.clone(),
        statement_rows: candidate.rows.clone(),
        fee_account: scope.fee_account.filter(|_| candidate.fee != 0),
        window: scope.window,
    };
    let by = Signature {
        user,
        reason: REASON,
    };
    Ok(Saved::Group(book.match_bank_group(&group, by)?))
}
