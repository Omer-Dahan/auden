//! The AI settings of the registry, the consent and approval of each business, and the log of
//! what was sent. The key is kept apart, by [`KeyStore`].

use auden_core::business::BusinessNumber;
use chrono::{Datelike, Local};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::identity::Actor;
use crate::{BusinessDb, KeyStore, StoreError};

/// The actions that may be switched to run without approval. Only reversible ones belong here.
pub const AI_ACTIONS: [&str; 1] = ["bank-match"];

/// How long the log keeps the body of a request.
const BODY_DAYS: u32 = 30;

#[derive(Debug, thiserror::Error)]
pub enum AiSettingsError {
    #[error("לא הוגדרה כתובת שרת. קודם מגדירים אותה עם ai settings --server")]
    NoServer,
    #[error("המפתח חייב להיות שורה אחת, בלי רווחים, באורך {0} תווים לפחות")]
    BadKey(usize),
    #[error("פעולה לא מוכרת: {0} (אפשרי: {known})", known = AI_ACTIONS.join(", "))]
    UnknownAction(String),
    #[error("תקרת הטוקנים חייבת להיות מספר חיובי")]
    ZeroCap,
    #[error("לא נמצאה שליחה מספר {0}")]
    NoSuchSend(i64),
    #[error("המפתח השמור לא נקרא. יש להקליד אותו מחדש")]
    UnreadableKey,
    #[error("לא נמצאה תיקיית המשתמש לשמירת המפתח")]
    NoUserFolder,
}

/// The settings shared by all businesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSettings {
    /// The provider's base address, empty until one is typed.
    pub server: String,
    pub model: String,
    pub run_tokens: u32,
    pub month_tokens: u32,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            model: String::new(),
            run_tokens: 50_000,
            month_tokens: 1_000_000,
        }
    }
}

/// Whether a suggestion is saved only once a person approved it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Approval {
    #[default]
    Ask,
    Auto,
}

impl Approval {
    pub fn code(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }
}

/// The choices of one business.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiBook {
    /// Whether its data may go to the server now configured.
    pub consent: bool,
    pub approval: Approval,
    /// Members of [`AI_ACTIONS`].
    pub auto_actions: Vec<String>,
}

/// One request to a provider, as it goes into the log.
#[derive(Debug, Clone, Copy)]
pub struct AiSend<'a> {
    pub business: Option<&'a BusinessNumber>,
    pub action: &'a str,
    pub server: &'a str,
    pub model: &'a str,
    pub bytes: u64,
    pub tokens: u64,
    pub outcome: &'a str,
    /// After masking.
    pub body: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiLogRow {
    pub id: i64,
    pub at: String,
    pub number: Option<String>,
    pub os_user: String,
    pub action: String,
    pub server: String,
    pub model: String,
    pub bytes: u64,
    pub tokens: u64,
    pub outcome: String,
    /// `None` once it is older than 30 days.
    pub body: Option<String>,
}

/// The form in which two addresses are compared.
fn normalized(server: &str) -> &str {
    server.trim().trim_end_matches('/')
}

impl BusinessDb {
    pub fn ai_settings(&self) -> Result<AiSettings, StoreError> {
        let stored = self
            .conn
            .query_row(
                "SELECT server, model, run_tokens, month_tokens FROM ai_setting",
                [],
                |row| {
                    Ok(AiSettings {
                        server: row.get(0)?,
                        model: row.get(1)?,
                        run_tokens: row.get(2)?,
                        month_tokens: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(stored.unwrap_or_default())
    }

    /// A new server cancels every consent and deletes this user's key, which was typed for the
    /// old one. A new server or model turns every automatic action off.
    pub fn set_ai_settings(
        &self,
        settings: &AiSettings,
        keys: &KeyStore,
    ) -> Result<(), StoreError> {
        if settings.run_tokens == 0 || settings.month_tokens == 0 {
            return Err(AiSettingsError::ZeroCap.into());
        }
        let server = normalized(&settings.server);
        let model = settings.model.trim();
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let before = self.ai_settings()?;
        tx.execute(
            "INSERT OR REPLACE INTO ai_setting (id, server, model, run_tokens, month_tokens) \
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![server, model, settings.run_tokens, settings.month_tokens],
        )?;
        let moved = before.server != server;
        if moved {
            tx.execute(
                "UPDATE ai_book SET consent_server = NULL, consent_at = NULL, consent_by = NULL",
                [],
            )?;
        }
        if moved || before.model != model {
            tx.execute("UPDATE ai_book SET approval = 'ask', auto_actions = ''", [])?;
        }
        tx.commit()?;
        if moved {
            keys.delete_unless_for(server)?;
        }
        Ok(())
    }

    pub fn ai_book(&self, number: &BusinessNumber) -> Result<AiBook, StoreError> {
        self.find_business(number)?;
        let server = self.ai_settings()?.server;
        let stored = self
            .conn
            .query_row(
                "SELECT consent_server, approval, auto_actions FROM ai_book \
                 JOIN business ON business.id = ai_book.business WHERE business.number = ?1",
                [number.as_str()],
                |row| {
                    let consented: Option<String> = row.get(0)?;
                    Ok(AiBook {
                        consent: consented.is_some_and(|at| at == server),
                        approval: match row.get::<_, String>(1)?.as_str() {
                            "auto" => Approval::Auto,
                            _ => Approval::Ask,
                        },
                        auto_actions: row
                            .get::<_, String>(2)?
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect(),
                    })
                },
            )
            .optional()?;
        Ok(stored.unwrap_or_default())
    }

    /// Consent is given to the server configured now, by the operating system user.
    pub fn set_ai_book(&self, number: &BusinessNumber, book: &AiBook) -> Result<(), StoreError> {
        if let Some(unknown) = book
            .auto_actions
            .iter()
            .find(|action| !AI_ACTIONS.contains(&action.as_str()))
        {
            return Err(AiSettingsError::UnknownAction(unknown.clone()).into());
        }
        let before = self.ai_book(number)?;
        let server = self.ai_settings()?.server;
        if book.consent && server.is_empty() {
            return Err(AiSettingsError::NoServer.into());
        }
        let mut actions = book.auto_actions.clone();
        actions.sort();
        actions.dedup();
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO ai_book (business, approval, auto_actions) \
             SELECT id, ?2, ?3 FROM business WHERE number = ?1 \
             ON CONFLICT (business) DO UPDATE SET approval = ?2, auto_actions = ?3",
            params![number.as_str(), book.approval.code(), actions.join(" ")],
        )?;
        // Left as it was when unchanged, so that it keeps who consented and when.
        if book.consent != before.consent {
            let given = book.consent.then(|| {
                (
                    server,
                    Local::now().to_rfc3339(),
                    Actor::current().name().to_owned(),
                )
            });
            let (server, at, by) = match given {
                Some((server, at, by)) => (Some(server), Some(at), Some(by)),
                None => (None, None, None),
            };
            tx.execute(
                "UPDATE ai_book SET consent_server = ?2, consent_at = ?3, consent_by = ?4 \
                 WHERE business = (SELECT id FROM business WHERE number = ?1)",
                params![number.as_str(), server, at, by],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Adds a line to the send log and returns its number.
    pub fn record_ai_send(&self, send: &AiSend<'_>) -> Result<i64, StoreError> {
        self.expire_ai_bodies()?;
        self.conn.execute(
            "INSERT INTO ai_log \
             (at, number, os_user, action, server, model, bytes, tokens, outcome, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                Local::now().to_rfc3339(),
                send.business.map(BusinessNumber::as_str),
                Actor::current().name(),
                send.action,
                send.server,
                send.model,
                send.bytes as i64,
                send.tokens as i64,
                send.outcome,
                send.body,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The send log, newest first, of one business or of all.
    pub fn ai_log(&self, number: Option<&BusinessNumber>) -> Result<Vec<AiLogRow>, StoreError> {
        self.expire_ai_bodies()?;
        let mut statement = self.conn.prepare(
            "SELECT id, at, number, os_user, action, server, model, bytes, tokens, outcome, body \
             FROM ai_log WHERE ?1 IS NULL OR number = ?1 ORDER BY id DESC",
        )?;
        let rows = statement.query_map([number.map(BusinessNumber::as_str)], |row| {
            Ok(AiLogRow {
                id: row.get(0)?,
                at: row.get(1)?,
                number: row.get(2)?,
                os_user: row.get(3)?,
                action: row.get(4)?,
                server: row.get(5)?,
                model: row.get(6)?,
                bytes: row.get::<_, i64>(7)? as u64,
                tokens: row.get::<_, i64>(8)? as u64,
                outcome: row.get(9)?,
                body: row.get(10)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Tokens used since the first of this month, by all businesses.
    pub fn ai_tokens_this_month(&self) -> Result<u64, StoreError> {
        let today = Local::now().date_naive();
        let month = format!("{:04}-{:02}", today.year(), today.month());
        let tokens: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(tokens), 0) FROM ai_log WHERE substr(at, 1, 7) = ?1",
            [month],
            |row| row.get(0),
        )?;
        Ok(tokens as u64)
    }

    /// Removes the bodies that are too old. Asks first, so that nothing is written when there
    /// are none.
    pub(crate) fn expire_ai_bodies(&self) -> Result<(), StoreError> {
        let old = "body IS NOT NULL AND julianday(at) < julianday('now', ?1)";
        let age = format!("-{BODY_DAYS} days");
        let any: bool = self.conn.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM ai_log WHERE {old})"),
            [&age],
            |row| row.get(0),
        )?;
        if any {
            self.conn.execute(
                &format!("UPDATE ai_log SET body = NULL WHERE {old}"),
                [&age],
            )?;
        }
        Ok(())
    }
}
