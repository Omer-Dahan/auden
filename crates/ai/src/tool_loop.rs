//! The conversation with the model while it asks for tools, within fixed limits.

use serde_json::Value;

use crate::facts::Facts;
use crate::gate::{AiError, Gate, Reply};
use crate::mask::{Masker, Outbound};

/// Requests to the model in one run.
pub const MAX_ROUNDS: usize = 6;
pub const MAX_TOOL_CALLS: usize = 12;

const UNKNOWN_TOOL: &str = "כלי לא מוכר";
const BAD_ARGUMENTS: &str = "ארגומנטים לא תקינים";
/// The book is chosen by the program, never by the model.
const PINNED: [&str; 2] = ["book", "db"];

/// Runs the tools of an action.
pub trait ToolHost {
    /// `masker` resolves the tokens among the arguments. A failure is a sentence written in
    /// the code, which is what the model is told.
    fn call(
        &mut self,
        name: &str,
        arguments: &Value,
        masker: &Masker,
    ) -> Result<Facts, &'static str>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The model's last words, with tokens. `None` when a limit stopped the run.
    pub text: Option<String>,
    pub tool_calls: usize,
}

/// Watches the requests of a run: what may be sent, and what was.
pub trait Observer {
    /// An error stops the run before the request leaves.
    fn before(&mut self) -> Result<(), AiError> {
        Ok(())
    }

    fn after(
        &mut self,
        _request: &Outbound,
        _result: &Result<Reply, AiError>,
    ) -> Result<(), AiError> {
        Ok(())
    }
}

struct Unwatched;

impl Observer for Unwatched {}

pub fn run(
    gate: &Gate,
    masker: &mut Masker,
    outbound: Outbound,
    host: &mut dyn ToolHost,
) -> Result<Outcome, AiError> {
    run_observed(gate, masker, outbound, host, &mut Unwatched)
}

pub fn run_observed(
    gate: &Gate,
    masker: &mut Masker,
    mut outbound: Outbound,
    host: &mut dyn ToolHost,
    observer: &mut dyn Observer,
) -> Result<Outcome, AiError> {
    let mut tool_calls = 0;
    for round in 1..=MAX_ROUNDS {
        observer.before()?;
        let result = gate.send(&outbound);
        observer.after(&outbound, &result)?;
        let reply = result?;
        if reply.calls().is_empty() {
            return Ok(Outcome {
                text: reply.content().map(str::to_owned),
                tool_calls,
            });
        }
        // Results of the last round could not be sent back, so its tools are not run.
        if round == MAX_ROUNDS || tool_calls + reply.calls().len() > MAX_TOOL_CALLS {
            break;
        }
        outbound.push_reply(&reply);
        for call in reply.calls() {
            tool_calls += 1;
            let result = if outbound.offers(&call.name) {
                match serde_json::from_str::<Value>(&call.arguments) {
                    Ok(arguments)
                        if arguments.is_object()
                            && PINNED.iter().all(|key| arguments.get(key).is_none()) =>
                    {
                        host.call(&call.name, &arguments, masker)
                    }
                    _ => Err(BAD_ARGUMENTS),
                }
            } else {
                Err(UNKNOWN_TOOL)
            };
            match result {
                Ok(facts) => masker.add_result(&mut outbound, &call.id, &facts),
                Err(reason) => masker.add_refusal(&mut outbound, &call.id, reason),
            }
        }
    }
    Ok(Outcome {
        text: None,
        tool_calls,
    })
}
