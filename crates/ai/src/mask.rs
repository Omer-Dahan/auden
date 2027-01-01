//! Turns facts and typed text into what may leave. [`Outbound`] is built here and nowhere
//! else, so whatever the gate sends has been through the masker.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use auden_core::money::format_agorot;
use auden_store::{BookDb, BusinessDb, StoreError};
use serde_json::{Map, Value, json};

use crate::facts::{Facts, RefKind};
use crate::gate::Reply;
use crate::scan::Secrets;

const HIDDEN: &str = "[מוסתר]";
const UNKNOWN: &str = "פריט לא מזוהה";

/// The closed vocabulary: the only words of typed text that leave.
const VOCABULARY: &str = "
    העברה העברת בנקאית שיק שיקים המחאה המחאות הפקדה הפקדת משיכה משיכת מזומן כרטיס אשראי
    חיוב זיכוי החזר עמלה עמלת עמלות ריבית דמי ניהול הוראת קבע הרשאה לחיוב משכורת שכר
    מע\"מ מס הכנסה ביטוח לאומי ניכויים מקדמה מקדמות ארנונה חשמל מים דלק תקשורת טלפון אינטרנט
    שכירות ביטוח הלוואה החזרי פירעון תשלום תקבול קבלה חשבונית חשבון סליקה ביט פייבוקס
    סניף בנק יתרה העמלה ועד אגרה קנס
";

/// A word as it is compared: letters and digits only, lower case, no quotes or vowel points.
pub(crate) fn normal_word(word: &str) -> String {
    word.chars()
        .filter(|&c| c.is_alphanumeric() && !('\u{0591}'..='\u{05C7}').contains(&c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// A tool the model may call. All of it is written in the code.
#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// A JSON schema.
    pub parameters: &'static str,
}

/// What a token stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Party(i64),
    Ref(RefKind, i64),
}

/// The model's text with the names put back.
#[derive(Debug, PartialEq, Eq)]
pub struct Restored {
    pub text: String,
    /// A token was never sent: whatever it is part of cannot be trusted.
    pub unknown: bool,
}

/// A request that may leave: only the masker creates one.
pub struct Outbound {
    messages: Vec<Value>,
    tools: Vec<ToolSpec>,
    secrets: Arc<Secrets>,
}

impl Outbound {
    /// Keeps the model's own message, which the next request has to repeat.
    pub fn push_reply(&mut self, reply: &Reply) {
        self.messages.push(reply.message());
    }

    pub fn offers(&self, tool: &str) -> bool {
        self.tools.iter().any(|offered| offered.name == tool)
    }

    /// The request as it would leave for `model`. Reading it sends nothing.
    pub fn preview(&self, model: &str) -> Value {
        self.body(model)
    }

    pub(crate) fn has_tools(&self) -> bool {
        !self.tools.is_empty()
    }

    pub(crate) fn secrets(&self) -> &Secrets {
        &self.secrets
    }

    pub(crate) fn body(&self, model: &str) -> Value {
        let mut body = json!({ "model": model, "messages": self.messages });
        if self.has_tools() {
            let tools = self.tools.iter().map(|tool| {
                let parameters: Value = serde_json::from_str(tool.parameters)
                    .unwrap_or_else(|_| json!({ "type": "object" }));
                json!({ "type": "function", "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": parameters,
                }})
            });
            body["tools"] = tools.collect();
        }
        body
    }
}

/// One run or one conversation. The token map lives here, in memory only.
pub struct Masker {
    /// Card names as normalized words, longest first.
    cards: Vec<(Vec<String>, i64)>,
    names: HashMap<i64, String>,
    vocabulary: HashMap<String, &'static str>,
    tokens: HashMap<Target, String>,
    targets: HashMap<String, Target>,
    numbers: HashSet<u32>,
    secrets: Arc<Secrets>,
}

impl Masker {
    pub fn new(registry: &BusinessDb, book: &BookDb) -> Result<Self, StoreError> {
        let mut cards = Vec::new();
        let mut names = HashMap::new();
        for card in book.list_customers()? {
            let words: Vec<String> = card
                .customer
                .name
                .split_whitespace()
                .map(normal_word)
                .filter(|word| !word.is_empty())
                .collect();
            if !words.is_empty() {
                cards.push((words, card.id));
            }
            names.insert(card.id, card.customer.name);
        }
        cards.sort_by_key(|(words, _)| std::cmp::Reverse(words.len()));
        Ok(Self {
            cards,
            names,
            vocabulary: VOCABULARY
                .split_whitespace()
                .map(|word| (normal_word(word), word))
                .collect(),
            tokens: HashMap::new(),
            targets: HashMap::new(),
            numbers: HashSet::new(),
            secrets: Arc::new(Secrets::new(registry.identifying_values(book)?)),
        })
    }

    /// An empty request with the instructions and the tools of one action.
    pub fn start(&self, system: &'static str, tools: &[ToolSpec]) -> Outbound {
        Outbound {
            messages: vec![json!({ "role": "system", "content": system })],
            tools: tools.to_vec(),
            secrets: Arc::clone(&self.secrets),
        }
    }

    pub fn add_facts(&mut self, outbound: &mut Outbound, facts: &Facts) {
        let content = self.mask(facts).to_string();
        outbound
            .messages
            .push(json!({ "role": "user", "content": content }));
    }

    /// Text the user typed.
    pub fn add_text(&mut self, outbound: &mut Outbound, text: &str) {
        let content = self.free(text);
        outbound
            .messages
            .push(json!({ "role": "user", "content": content }));
    }

    pub fn add_result(&mut self, outbound: &mut Outbound, call_id: &str, facts: &Facts) {
        let content = self.mask(facts).to_string();
        outbound
            .messages
            .push(json!({ "role": "tool", "tool_call_id": call_id, "content": content }));
    }

    pub(crate) fn add_refusal(
        &mut self,
        outbound: &mut Outbound,
        call_id: &str,
        reason: &'static str,
    ) {
        self.add_result(outbound, call_id, &Facts::Label(reason));
    }

    /// What a token in a reply or in a tool argument stands for.
    pub fn resolve(&self, token: &str) -> Option<Target> {
        self.targets.get(token).copied()
    }

    /// The card named in `text`, when exactly one is. Used here, nothing of it leaves.
    pub fn card_in(&self, text: &str) -> Option<i64> {
        let words: Vec<String> = text
            .split_whitespace()
            .map(normal_word)
            .filter(|word| !word.is_empty())
            .collect();
        let mut found = None;
        let mut at = 0;
        while at < words.len() {
            let card = self
                .cards
                .iter()
                .find(|(name, _)| words[at..].starts_with(name));
            if let Some((name, id)) = card {
                if found.is_some_and(|other| other != *id) {
                    return None;
                }
                found = Some(*id);
                at += name.len();
            } else {
                at += 1;
            }
        }
        found
    }

    /// Puts names back where the reply has tokens.
    pub fn restore(&self, reply: &str) -> Restored {
        let mut text = String::new();
        let mut unknown = false;
        let mut rest = reply;
        while let Some(start) = rest.find("[[") {
            let Some(length) = rest[start..].find("]]") else {
                break;
            };
            let end = start + length + 2;
            text.push_str(&rest[..start]);
            let token = &rest[start..end];
            match self.resolve(token) {
                Some(Target::Party(card)) => match self.names.get(&card) {
                    Some(name) => text.push_str(name),
                    None => unknown = true,
                },
                // A record is shown by the screen, which knows it by its token.
                Some(Target::Ref(..)) => text.push_str(token),
                None => {
                    unknown = true;
                    text.push_str(UNKNOWN);
                }
            }
            rest = &rest[end..];
        }
        text.push_str(rest);
        Restored { text, unknown }
    }

    fn mask(&mut self, facts: &Facts) -> Value {
        match facts {
            Facts::Label(label) => json!(label),
            Facts::Money(agorot) => json!(format_agorot(*agorot)),
            Facts::Date(date) => json!(date.format("%Y-%m-%d").to_string()),
            Facts::Count(count) => json!(count),
            Facts::Party(card) => json!(self.token(Target::Party(*card))),
            Facts::Ref(kind, id) => json!(self.token(Target::Ref(*kind, *id))),
            Facts::Account(code) => json!(code),
            Facts::Free(text) => json!(self.free(text)),
            Facts::Secret(_) => json!(HIDDEN),
            Facts::List(items) => items.iter().map(|item| self.mask(item)).collect(),
            Facts::Record(fields) => Value::Object(
                fields
                    .iter()
                    .filter(|(_, value)| !matches!(value, Facts::Secret(_)))
                    .map(|(key, value)| ((*key).to_owned(), self.mask(value)))
                    .collect::<Map<_, _>>(),
            ),
        }
    }

    /// Random, so that two runs cannot be linked by their tokens. At most four digits, shorter
    /// than any number the scan looks for.
    fn token(&mut self, target: Target) -> String {
        if let Some(token) = self.tokens.get(&target) {
            return token.clone();
        }
        let range = if self.numbers.len() < 5_000 {
            9_999
        } else {
            u32::MAX - 1
        };
        let number = loop {
            // Without randomness from the system there is nothing safe to fall back on.
            let number = getrandom::u32().expect("system randomness") % range + 1;
            if self.numbers.insert(number) {
                break number;
            }
        };
        let letter = match target {
            Target::Party(_) => 'P',
            Target::Ref(kind, _) => kind.letter(),
        };
        let token = format!("[[{letter}{number}]]");
        self.tokens.insert(target, token.clone());
        self.targets.insert(token.clone(), target);
        token
    }

    /// Card names become tokens, dictionary words stay, everything else is hidden. Nothing of
    /// the input is copied: the result is made of tokens and words written here.
    fn free(&mut self, text: &str) -> String {
        let words: Vec<String> = text
            .split_whitespace()
            .map(normal_word)
            .filter(|word| !word.is_empty())
            .collect();
        let mut out = Vec::new();
        let mut at = 0;
        while at < words.len() {
            let card = self
                .cards
                .iter()
                .find(|(name, _)| words[at..].starts_with(name))
                .map(|(name, id)| (name.len(), *id));
            if let Some((length, id)) = card {
                out.push(self.token(Target::Party(id)));
                at += length;
                continue;
            }
            let word = self.vocabulary.get(&words[at]).copied().unwrap_or(HIDDEN);
            out.push(word.to_owned());
            at += 1;
        }
        out.join(" ")
    }
}
