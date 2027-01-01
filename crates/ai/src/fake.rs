//! A provider that answers from a script, without a network.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use crate::gate::{HttpRequest, HttpResponse, Transport, TransportError};

type Answer = Result<HttpResponse, TransportError>;

/// The bodies a [`Script`] received.
pub type Sent = Arc<Mutex<Vec<String>>>;

pub struct Script {
    answers: Mutex<VecDeque<Answer>>,
    sent: Sent,
}

impl Script {
    /// Answers in order. Past the end the provider is unreachable.
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> (Self, Sent) {
        let sent = Sent::default();
        let script = Self {
            answers: Mutex::new(answers.into_iter().collect()),
            sent: Arc::clone(&sent),
        };
        (script, sent)
    }
}

impl Transport for Script {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(String::from_utf8_lossy(request.body()).into_owned());
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or(Err(TransportError::Unreachable))
    }
}

fn completion(message: Value) -> Answer {
    let body = json!({ "choices": [{ "message": message, "finish_reason": "stop" }] });
    Ok(HttpResponse {
        status: 200,
        body: body.to_string().into_bytes(),
    })
}

/// A reply of text.
pub fn say(text: &str) -> Answer {
    completion(json!({ "role": "assistant", "content": text }))
}

/// A reply of text that says what it cost.
pub fn say_counted(text: &str, input: u64, output: u64) -> Answer {
    let body = json!({
        "choices": [{ "message": { "role": "assistant", "content": text },
                      "finish_reason": "stop" }],
        "usage": { "prompt_tokens": input, "completion_tokens": output },
    });
    Ok(HttpResponse {
        status: 200,
        body: body.to_string().into_bytes(),
    })
}

/// A reply asking for tools, as pairs of name and JSON arguments.
pub fn call(tools: &[(&str, &str)]) -> Answer {
    let calls: Vec<Value> = tools
        .iter()
        .enumerate()
        .map(|(index, (name, arguments))| {
            json!({ "id": format!("call_{index}"), "type": "function",
                    "function": { "name": name, "arguments": arguments } })
        })
        .collect();
    completion(json!({ "role": "assistant", "content": null, "tool_calls": calls }))
}
