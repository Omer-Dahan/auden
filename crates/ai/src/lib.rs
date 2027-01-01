//! The AI layer. Everything that leaves the computer goes through [`Gate`], which takes only
//! what the [`Masker`] built: there is no way to hand it a string of the caller's.

pub mod facts;
pub mod fake;
mod gate;
mod mask;
mod scan;
mod tool_loop;

pub use facts::{Facts, RefKind};
pub use gate::{
    AiError, ApiKey, Endpoint, Gate, HttpRequest, HttpResponse, Method, Reply, Timeouts, ToolCall,
    Transport, TransportError,
};
pub use mask::{Masker, Outbound, Restored, Target, ToolSpec};
pub use scan::Leak;
pub use tool_loop::{MAX_ROUNDS, MAX_TOOL_CALLS, Outcome, ToolHost, run};
