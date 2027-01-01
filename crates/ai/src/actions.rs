//! The registry of actions. It is written in the code and not in a file, because an action
//! decides what the model may see and what may be written.

pub mod bank_match;

use auden_store::{BookDb, StoreError};
use serde_json::Value;

use crate::mask::{Masker, ToolSpec};

/// What an action hands back to the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Proposals,
    Letter,
    Findings,
}

/// What approving an action's output may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    BankMatch,
    /// Changes balances, so it is never saved without approval.
    FeeEntry,
}

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub prompt: &'static str,
    pub gather:
        fn(&BookDb, &Masker, &bank_match::Scope) -> Result<bank_match::Gathered, StoreError>,
    pub tools: &'static [ToolSpec],
    pub output: Output,
    pub writes: &'static [WriteKind],
    pub check: fn(&bank_match::Gathered, &Masker, &Value) -> bank_match::Checked,
}

pub const ACTIONS: [Action; 1] = [Action {
    id: bank_match::ID,
    label: "חיפוש התאמות",
    prompt: include_str!("actions/bank_match.txt"),
    gather: bank_match::gather,
    tools: &bank_match::TOOLS,
    output: Output::Proposals,
    writes: &[WriteKind::BankMatch, WriteKind::FeeEntry],
    check: bank_match::check,
}];
