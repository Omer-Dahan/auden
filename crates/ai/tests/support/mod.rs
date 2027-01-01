//! A book to work with and an OpenAI-like server on a local port.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use auden_ai::{ApiKey, Endpoint, Gate, Masker, Timeouts, ToolSpec};
use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_core::customer::{CardKind, Customer, TaxId, WithholdingRate};
use auden_store::{BookDb, BusinessDb};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const KEY: &str = "sk-test-0000";
pub const TOOL: ToolSpec = ToolSpec {
    name: "bank_open_lines",
    description: "Open lines of the bank statement",
    parameters: r#"{"type":"object"}"#,
};

pub struct Books {
    pub _dir: TempDir,
    pub registry: BusinessDb,
    pub book: BookDb,
}

impl Books {
    pub fn masker(&self) -> Masker {
        Masker::new(&self.registry, &self.book).unwrap()
    }
}

pub fn books(business_name: &str, phone: &str, email: &str) -> Books {
    let dir = tempfile::tempdir().unwrap();
    let registry = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    registry
        .add_business(&Business {
            name: business_name.to_owned(),
            number: number.clone(),
            kind: BusinessType::Company,
            address: String::new(),
            phone: phone.to_owned(),
            email: email.to_owned(),
            start_year: None,
            active: true,
            vat_status: BusinessType::Company.default_vat_status(),
        })
        .unwrap();
    let book = registry.open_book(&number).unwrap();
    Books {
        _dir: dir,
        registry,
        book,
    }
}

pub fn card(name: &str) -> Customer {
    Customer {
        name: name.to_owned(),
        kind: CardKind::Customer,
        tax_id: None,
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

/// The usual book: one card with every identifying value.
pub fn carpenter() -> Books {
    let books = books("משרד ברקוביץ", "03-5551234", "office@berko.co.il");
    books
        .book
        .add_customer(&Customer {
            tax_id: Some(TaxId::from_source("123456782").unwrap()),
            contact: "יוסי כהן".to_owned(),
            phone: "054-7654321".to_owned(),
            email: "alon@wood.co.il".to_owned(),
            ..card("נגריית אלון בע\"מ")
        })
        .unwrap();
    books
}

#[derive(Clone)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
    pub delay: Duration,
    /// Announce more bytes than are sent, then hang up.
    pub truncated: bool,
}

pub fn status(status: u16, body: &str) -> Answer {
    Answer {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
        delay: Duration::ZERO,
        truncated: false,
    }
}

pub fn reply(message: Value) -> Answer {
    status(
        200,
        &json!({ "choices": [{ "message": message, "finish_reason": "stop" }] }).to_string(),
    )
}

pub fn text(content: &str) -> Answer {
    reply(json!({ "role": "assistant", "content": content }))
}

pub fn tool_call(name: &str) -> Answer {
    reply(
        json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": "c1",
        "type": "function", "function": { "name": name, "arguments": "{}" } }] }),
    )
}

pub struct Server {
    pub url: String,
    /// Every request as received, head and body.
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Serves the answers in order, repeating the last.
    pub fn start(answers: Vec<Answer>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for (index, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let answer = answers[index.min(answers.len() - 1)].clone();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    continue;
                }
                seen.lock()
                    .unwrap()
                    .push(format!("{head}\r\n{}", String::from_utf8_lossy(&body)));
                std::thread::sleep(answer.delay);
                let announced = answer.body.len() + if answer.truncated { 100 } else { 0 };
                let mut response = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {announced}\r\nConnection: close\r\n",
                    answer.status
                );
                for (name, value) in &answer.headers {
                    response.push_str(&format!("{name}: {value}\r\n"));
                }
                response.push_str("\r\n");
                response.push_str(&answer.body);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Self { url, requests }
    }

    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    pub fn gate(&self) -> Gate {
        Gate::new(
            Endpoint::parse(&self.url).unwrap(),
            "test-model",
            Some(ApiKey::new(KEY)),
        )
        .with_timeouts(Timeouts {
            connect: Duration::from_secs(2),
            request: Duration::from_millis(1500),
            retry_pause: Duration::from_millis(10),
        })
    }
}
