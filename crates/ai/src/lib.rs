//! The AI layer. Everything that leaves the computer goes through [`Gate`], which takes only
//! what the [`Masker`] built: there is no way to hand it a string of the caller's.

pub mod actions;
pub mod facts;
pub mod fake;
mod gate;
mod mask;
mod scan;
mod setup;
mod tool_loop;

pub use facts::{Facts, RefKind};
pub use gate::{
    AiError, ApiKey, Endpoint, Gate, HttpRequest, HttpResponse, Method, Reply, Timeouts, ToolCall,
    Transport, TransportError, Usage,
};
pub use mask::{Masker, Outbound, Restored, Target, ToolSpec};
pub use scan::Leak;
pub use setup::gate_for;
pub use tool_loop::{MAX_ROUNDS, MAX_TOOL_CALLS, Observer, Outcome, ToolHost, run, run_observed};
