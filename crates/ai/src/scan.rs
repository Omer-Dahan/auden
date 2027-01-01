//! The last check before a request leaves: the final body is searched for the real names,
//! numbers, phones and emails of the book. It does not trust the masker.

use auden_store::Identifying;
use serde_json::Value;

/// What kind of value was found. The value itself is not repeated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leak {
    Name,
    Number,
    Phone,
    Email,
}

impl std::fmt::Display for Leak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Name => "שם",
            Self::Number => "מספר מזהה",
            Self::Phone => "מספר טלפון",
            Self::Email => "כתובת דוא\"ל",
        })
    }
}

/// Numbers shorter than this cannot be told from amounts and codes.
const MIN_DIGITS: usize = 5;
/// Names shorter than this must be whole words.
const MIN_INSIDE_WORD: usize = 4;

pub(crate) struct Secrets {
    names: Vec<String>,
    numbers: Vec<String>,
    phones: Vec<String>,
    emails: Vec<String>,
}

/// Words separated by one space, with quotes and vowel points dropped and punctuation read as
/// a space.
fn phrase(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|&c| !is_ignored(c))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .flat_map(char::to_lowercase)
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Quotes, vowel points and direction marks, which change nothing about what is written.
fn is_ignored(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '`' | '״' | '׳' | '“' | '”' | '‘' | '’'
            | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}'..='\u{05C7}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// The runs of digits in a text, joined across a single space or hyphen.
fn digit_runs(text: &str) -> Vec<String> {
    let mut runs = vec![String::new()];
    let mut separated = false;
    for c in text.chars().filter(|&c| !is_ignored(c)) {
        if c.is_ascii_digit() {
            if let Some(run) = runs.last_mut() {
                run.push(c);
            }
            separated = false;
        } else if !separated && (c == ' ' || c == '-') {
            separated = true;
        } else {
            runs.push(String::new());
            separated = false;
        }
    }
    runs.retain(|run| run.len() >= MIN_DIGITS);
    runs
}

impl Secrets {
    pub(crate) fn new(found: Identifying) -> Self {
        let numbers = |values: Vec<String>| -> Vec<String> {
            values
                .iter()
                .map(|value| digits(value))
                .filter(|value| value.len() >= MIN_DIGITS)
                .collect()
        };
        let mut phones = numbers(found.phones);
        // The same phone written with the country code has no leading zero.
        let international: Vec<String> = phones
            .iter()
            .filter_map(|phone| phone.strip_prefix('0'))
            .filter(|rest| rest.len() >= 8)
            .map(str::to_owned)
            .collect();
        phones.extend(international);
        Self {
            names: found
                .names
                .iter()
                .map(|name| phrase(name))
                .filter(|name| name.chars().count() >= 2)
                .collect(),
            numbers: numbers(found.numbers),
            phones,
            emails: found
                .emails
                .iter()
                .map(|email| email.trim().to_lowercase())
                .filter(|email| !email.is_empty())
                .collect(),
        }
    }

    /// Searches every key, string and number of a request, and JSON written inside a string.
    pub(crate) fn find(&self, body: &Value) -> Option<Leak> {
        match body {
            Value::String(text) => {
                let nested = serde_json::from_str::<Value>(text)
                    .ok()
                    .filter(|value| !value.is_string());
                self.find_in(text)
                    .or_else(|| nested.and_then(|value| self.find(&value)))
            }
            Value::Number(number) => self.find_in(&number.to_string()),
            Value::Array(items) => items.iter().find_map(|item| self.find(item)),
            Value::Object(fields) => fields
                .iter()
                .find_map(|(key, value)| self.find_in(key).or_else(|| self.find(value))),
            Value::Null | Value::Bool(_) => None,
        }
    }

    fn find_in(&self, text: &str) -> Option<Leak> {
        let lower = text.to_lowercase();
        if self.emails.iter().any(|email| lower.contains(email)) {
            return Some(Leak::Email);
        }
        let runs = digit_runs(text);
        let has = |number: &String| runs.iter().any(|run| run.contains(number.as_str()));
        if self.phones.iter().any(has) {
            return Some(Leak::Phone);
        }
        if self.numbers.iter().any(has) {
            return Some(Leak::Number);
        }
        let words = format!(" {} ", phrase(text));
        let named = self.names.iter().any(|name| {
            if name.chars().count() >= MIN_INSIDE_WORD {
                words.contains(name.as_str())
            } else {
                words.contains(&format!(" {name} "))
            }
        });
        named.then_some(Leak::Name)
    }
}
