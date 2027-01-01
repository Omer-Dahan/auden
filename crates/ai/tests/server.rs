//! The bytes on the wire, and one test per row of the error table.

mod support;

use std::time::Duration;

use auden_ai::{AiError, Endpoint, Gate, Reply};
use support::{KEY, Server, TOOL, carpenter, status, text};

fn send(server: &Server) -> Result<Reply, AiError> {
    let books = carpenter();
    let mut masker = books.masker();
    let mut outbound = masker.start("Match the lines.", &[TOOL]);
    masker.add_text(&mut outbound, "העברה");
    server.gate().send(&outbound)
}

fn error_of(answer: support::Answer) -> (String, usize) {
    let server = Server::start(vec![answer]);
    let error = send(&server).unwrap_err();
    (error.to_string(), server.requests().len())
}

#[test]
fn sends_the_key_as_a_header_and_the_tools_in_the_body() {
    let server = Server::start(vec![text("ok")]);
    assert_eq!(send(&server).unwrap().content(), Some("ok"));
    let request = &server.requests()[0];
    assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
    let lower = request.to_lowercase();
    assert!(lower.contains(&format!("authorization: bearer {KEY}")));
    assert!(lower.contains("content-type: application/json"));
    assert!(request.contains(r#""model":"test-model""#));
    assert!(request.contains(r#""name":"bank_open_lines""#));
}

#[test]
fn a_connection_check_asks_for_models_and_sends_no_body() {
    let server = Server::start(vec![status(200, "{}")]);
    server.gate().check_connection().unwrap();
    let request = &server.requests()[0];
    assert!(request.starts_with("GET /v1/models HTTP/1.1"));
    assert!(request.ends_with("\r\n\r\n"));
}

#[test]
fn no_network() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let endpoint = Endpoint::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
    let error = Gate::new(endpoint, "m", None)
        .check_connection()
        .unwrap_err();
    assert!(matches!(error, AiError::NoNetwork));
    assert_eq!(error.to_string(), "אין חיבור לספק. הספר ממשיך לעבוד כרגיל");
}

#[test]
fn a_rejected_key_is_not_retried() {
    for code in [401, 403] {
        let (message, sent) = error_of(status(code, "{}"));
        assert_eq!(message, "המפתח נדחה. יש לבדוק אותו בהגדרות");
        assert_eq!(sent, 1);
        assert!(!message.contains(KEY));
    }
}

#[test]
fn not_found() {
    assert_eq!(error_of(status(404, "{}")).0, "הדגם או הכתובת לא נמצאו");
}

#[test]
fn a_rate_limit_is_retried_once() {
    let (message, sent) = error_of(status(429, "{}"));
    assert_eq!(message, "הספק מגביל את קצב הבקשות או שנגמרה היתרה");
    assert_eq!(sent, 2);
}

#[test]
fn a_server_error_is_retried_once() {
    let (message, sent) = error_of(status(500, "{}"));
    assert_eq!(message, "הספק החזיר שגיאה 500. כדאי לנסות שוב מאוחר יותר");
    assert_eq!(sent, 2);
    let server = Server::start(vec![status(500, "{}"), text("ok")]);
    assert_eq!(send(&server).unwrap().content(), Some("ok"));
}

#[test]
fn a_slow_provider_times_out() {
    let (message, _) = error_of(support::Answer {
        delay: Duration::from_secs(4),
        ..text("late")
    });
    assert_eq!(message, "הספק לא ענה בזמן. לא נשמר דבר");
}

#[test]
fn a_reply_that_cannot_be_checked_is_not_shown() {
    let bad = "המודל החזיר תשובה שאי אפשר לבדוק, ולכן היא לא מוצגת";
    let cut = support::Answer {
        truncated: true,
        ..text("half")
    };
    let length = status(
        200,
        r#"{"choices":[{"message":{"content":"a"},"finish_reason":"length"}]}"#,
    );
    let empty = status(200, r#"{"choices":[{"message":{"content":null}}]}"#);
    for answer in [cut, status(200, "{\"choices\":["), length, empty] {
        assert_eq!(error_of(answer).0, bad);
    }
}

#[test]
fn a_model_without_tools() {
    let body = r#"{"error":{"message":"test-model does not support tools"}}"#;
    assert_eq!(
        error_of(status(400, body)).0,
        "הדגם הזה לא מתאים. יש לבחור דגם שתומך בכלים"
    );
}

#[test]
fn a_redirect_is_refused_and_not_followed() {
    let elsewhere = Server::start(vec![text("taken")]);
    for code in [301, 302, 307, 308] {
        let server = Server::start(vec![support::Answer {
            headers: vec![("Location", format!("{}/chat/completions", elsewhere.url))],
            ..status(code, "")
        }]);
        assert!(matches!(send(&server), Err(AiError::Redirected)));
        assert_eq!(server.requests().len(), 1);
    }
    assert!(elsewhere.requests().is_empty());
}

#[test]
fn http_is_for_this_computer_only() {
    for address in [
        "http://example.com/v1",
        "http://192.168.1.10:11434/v1",
        "http://localhost.example.com/v1",
        "http://localhost@example.com/v1",
        "https://user@example.com/v1",
        "ftp://localhost/v1",
        "localhost:11434",
        "",
    ] {
        assert!(
            matches!(Endpoint::parse(address), Err(AiError::BadUrl)),
            "{address}"
        );
    }
    for address in [
        "http://localhost:11434/v1",
        "http://127.0.0.1/v1/",
        "http://[::1]:8080/v1",
        "https://api.example.com/v1",
    ] {
        assert!(Endpoint::parse(address).is_ok(), "{address}");
    }
}
