//! What leaves and what does not.

mod support;

use auden_ai::fake::{Script, call, say};
use auden_ai::{
    AiError, Endpoint, Facts, Gate, Leak, MAX_ROUNDS, MAX_TOOL_CALLS, Masker, RefKind, Target,
    ToolHost, ToolSpec, run,
};
use auden_core::customer::{Customer, TaxId};
use chrono::NaiveDate;
use serde_json::Value;
use support::{Server, TOOL, books, card, carpenter, text, tool_call};

struct Fixed(Facts);

impl ToolHost for Fixed {
    fn call(&mut self, _: &str, _: &Value, _: &Masker) -> Result<Facts, &'static str> {
        Ok(self.0.clone())
    }
}

fn scripted(
    answers: Vec<Result<auden_ai::HttpResponse, auden_ai::TransportError>>,
) -> (Gate, auden_ai::fake::Sent) {
    let (script, sent) = Script::new(answers);
    let endpoint = Endpoint::parse("https://provider.example/v1").unwrap();
    (
        Gate::with_transport(endpoint, "m", None, Box::new(script)),
        sent,
    )
}

#[test]
fn free_text_keeps_dictionary_words_and_tokens_only() {
    let books = carpenter();
    let mut masker = books.masker();
    let mut outbound = masker.start("s", &[]);
    masker.add_text(
        &mut outbound,
        "העברה מאת נגריית אלון בעמ 054-1234567 עבור חש 1042 מע״מ",
    );
    let (gate, sent) = scripted(vec![say("ok")]);
    gate.send(&outbound).unwrap();
    let body: Value = serde_json::from_str(&sent.lock().unwrap()[0]).unwrap();
    let content = body["messages"][1]["content"].as_str().unwrap();
    let words: Vec<&str> = content.split(' ').collect();
    let token = words[2];
    assert!(
        matches!(masker.resolve(token), Some(Target::Party(_))),
        "{content}"
    );
    assert_eq!(
        content,
        format!("העברה [מוסתר] {token} [מוסתר] [מוסתר] [מוסתר] [מוסתר] מע\"מ")
    );
}

#[test]
fn values_leave_by_their_type() {
    let books = carpenter();
    let mut masker = books.masker();
    let mut outbound = masker.start("s", &[]);
    masker.add_facts(
        &mut outbound,
        &Facts::Record(vec![
            ("kind", Facts::Label("פתוחה")),
            ("total", Facts::Money(117_000)),
            (
                "date",
                Facts::Date(NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()),
            ),
            ("count", Facts::Count(2)),
            ("party", Facts::Party(1)),
            ("doc", Facts::Ref(RefKind::Document, 1042)),
            ("account", Facts::Account(7010)),
            ("id", Facts::Secret("123456782".to_owned())),
            ("list", Facts::List(vec![Facts::Secret("x".to_owned())])),
        ]),
    );
    let (gate, sent) = scripted(vec![say("ok")]);
    gate.send(&outbound).unwrap();
    let body: Value = serde_json::from_str(&sent.lock().unwrap()[0]).unwrap();
    let facts: Value =
        serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(facts["total"], "1170.00");
    assert_eq!(facts["date"], "2026-11-03");
    assert_eq!(facts["account"], 7010);
    assert_eq!(facts["list"][0], "[מוסתר]");
    assert!(facts.get("id").is_none());
    let party = facts["party"].as_str().unwrap();
    assert!(party.starts_with("[[P"));
    let restored = masker.restore(&format!("מ-{party}"));
    assert_eq!(restored.text, "מ-נגריית אלון בע\"מ");
    assert!(!restored.unknown);
    assert!(masker.restore("[[P0]]").unknown);
}

#[test]
fn tokens_differ_between_runs() {
    let books = carpenter();
    let tokens: std::collections::HashSet<String> = (0..8)
        .map(|_| {
            let mut masker = books.masker();
            let mut outbound = masker.start("s", &[]);
            masker.add_facts(&mut outbound, &Facts::Party(1));
            let (gate, sent) = scripted(vec![say("ok")]);
            gate.send(&outbound).unwrap();
            sent.lock().unwrap()[0].clone()
        })
        .collect();
    assert!(tokens.len() > 1);
}

/// A label is the one text the masker passes as it is, so it stands for a mistake in the code.
#[test]
fn a_real_value_in_the_final_body_blocks_the_request() {
    for (label, leak) in [
        ("נגריית אלון בע״מ", Leak::Name),
        ("אצל יוסי  כהן", Leak::Name),
        ("משרד ברקוביץ", Leak::Name),
        ("123456782", Leak::Number),
        ("ח.פ 514000009", Leak::Number),
        ("054 765 4321", Leak::Phone),
        ("+972-54-7654321", Leak::Phone),
        ("ALON@wood.co.il", Leak::Email),
        ("office@berko.co.il", Leak::Email),
    ] {
        let books = carpenter();
        let mut masker = books.masker();
        let mut outbound = masker.start("s", &[]);
        masker.add_facts(&mut outbound, &Facts::Label(label));
        let (gate, sent) = scripted(vec![say("ok")]);
        let error = gate.send(&outbound).unwrap_err();
        assert!(
            matches!(error, AiError::Blocked(found) if found == leak),
            "{label}: {error}"
        );
        assert!(sent.lock().unwrap().is_empty(), "{label}");
    }
}

#[test]
fn the_loop_stops_at_its_limits() {
    let books = carpenter();
    let one = || call(&[(TOOL.name, "{}")]);
    let mut masker = books.masker();
    let (gate, sent) = scripted((0..10).map(|_| one()).collect());
    let outbound = masker.start("s", &[TOOL]);
    let outcome = run(&gate, &mut masker, outbound, &mut Fixed(Facts::Count(1))).unwrap();
    assert_eq!(outcome.text, None);
    assert_eq!(sent.lock().unwrap().len(), MAX_ROUNDS);
    assert_eq!(outcome.tool_calls, MAX_ROUNDS - 1);

    let five = [(TOOL.name, "{}"); 5];
    let (gate, sent) = scripted((0..10).map(|_| call(&five)).collect());
    let outbound = masker.start("s", &[TOOL]);
    let outcome = run(&gate, &mut masker, outbound, &mut Fixed(Facts::Count(1))).unwrap();
    assert_eq!(sent.lock().unwrap().len(), 3);
    assert!(outcome.tool_calls <= MAX_TOOL_CALLS);
}

#[test]
fn the_model_cannot_pick_the_book_or_an_unlisted_tool() {
    let books = carpenter();
    let mut masker = books.masker();
    let (gate, sent) = scripted(vec![
        call(&[
            (TOOL.name, r#"{"book":"1"}"#),
            (TOOL.name, "not json"),
            ("doc_cancel", "{}"),
        ]),
        say("done"),
    ]);
    let outbound = masker.start("s", &[TOOL]);
    let outcome = run(
        &gate,
        &mut masker,
        outbound,
        &mut Fixed(Facts::Label("ran")),
    )
    .unwrap();
    assert_eq!(outcome.text.as_deref(), Some("done"));
    let second = sent.lock().unwrap()[1].clone();
    assert!(!second.contains(r#"\"ran\""#));
    assert!(second.contains("ארגומנטים לא תקינים") && second.contains("כלי לא מוכר"));
}

/// Every text column of every table, filled with its own marker.
fn fill_every_text_column(books: &support::Books) -> Vec<String> {
    let db = books.book.connection();
    let names = |sql: &str| -> Vec<(String, String)> {
        let mut statement = db.prepare(sql).unwrap();
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    db.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    for (trigger, _) in names("SELECT name, name FROM sqlite_master WHERE type = 'trigger'") {
        db.execute_batch(&format!("DROP TRIGGER \"{trigger}\""))
            .unwrap();
    }
    let tables = names(
        "SELECT name, name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> 'schema_version'",
    );
    let mut texts = Vec::new();
    let mut next = 0;
    for (table, _) in &tables {
        let columns = names(&format!(
            "SELECT name, type FROM pragma_table_info('{table}')"
        ));
        let values: Vec<String> = columns
            .iter()
            .map(|(_, kind)| {
                next += 1;
                if kind.eq_ignore_ascii_case("TEXT") {
                    format!("'zzcanary{next}'")
                } else {
                    next.to_string()
                }
            })
            .collect();
        db.execute_batch(&format!(
            "INSERT OR REPLACE INTO \"{table}\" VALUES ({})",
            values.join(", ")
        ))
        .unwrap_or_else(|error| panic!("{table}: {error}"));
        for (column, kind) in &columns {
            if kind.eq_ignore_ascii_case("TEXT") {
                let mut statement = db
                    .prepare(&format!("SELECT \"{column}\" FROM \"{table}\""))
                    .unwrap();
                let rows = statement
                    .query_map([], |row| row.get::<_, Option<String>>(0))
                    .unwrap();
                texts.extend(rows.filter_map(Result::unwrap));
            }
        }
    }
    texts
}

/// No action is registered yet, so this drives every way a book's text can reach a request:
/// facts, typed text and tool results, with every text column of the book and the registry.
#[test]
fn canary_no_marker_leaves() {
    let books = books(
        "zzcanarybusiness",
        "03-9998877",
        "zzcanary@registry.example",
    );
    let mut texts = fill_every_text_column(&books);
    // Cards are read back by type, so theirs are written through the store.
    books
        .book
        .connection()
        .execute_batch("DELETE FROM customer")
        .unwrap();
    let marked = Customer {
        tax_id: Some(TaxId::from_source("987654324").unwrap()),
        address: "zzcanarystreet".to_owned(),
        city: "zzcanarycity".to_owned(),
        contact: "zzcanarycontact".to_owned(),
        phone: "050-1112223".to_owned(),
        email: "zzcanary@card.example".to_owned(),
        ..card("zzcanarycard")
    };
    let id = books.book.add_customer(&marked).unwrap();
    texts.extend(
        [
            "zzcanarybusiness",
            "zzcanary@registry.example",
            "zzcanary@card.example",
            "zzcanarycard",
            "zzcanarycontact",
            "zzcanarystreet",
            "zzcanarycity",
            "03-9998877",
            "050-1112223",
            "987654324",
            "514000009",
        ]
        .map(str::to_owned),
    );
    assert!(texts.len() > 60, "{}", texts.len());

    let facts = Facts::List(
        texts
            .iter()
            .flat_map(|text| [Facts::Free(text.clone()), Facts::Secret(text.clone())])
            .chain([Facts::Party(id)])
            .collect(),
    );
    const SPEC: ToolSpec = TOOL;
    let server = Server::start(vec![tool_call(SPEC.name), text("done")]);
    let mut masker = books.masker();
    let mut outbound = masker.start("Check the books.", &[SPEC]);
    masker.add_facts(&mut outbound, &facts);
    masker.add_text(&mut outbound, &texts.join(" "));
    let outcome = run(&server.gate(), &mut masker, outbound, &mut Fixed(facts)).unwrap();
    assert_eq!(outcome.text.as_deref(), Some("done"));

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let received = request.to_lowercase();
        for marker in ["zzcanary", "9998877", "1112223", "987654324", "514000009"] {
            assert!(!received.contains(marker), "{marker} left");
        }
    }
    assert!(requests[1].contains("[[P"));
}
