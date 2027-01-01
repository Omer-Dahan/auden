//! The one way out. [`Gate`] alone holds the HTTP client, takes only an [`Outbound`] and
//! searches the final bytes before they leave.

use std::fmt;
use std::time::Duration;

use auden_store::StoreError;
use serde_json::{Value, json};
use ureq::http::Uri;

use crate::mask::Outbound;
use crate::scan::Leak;

const MAX_REPLY: u64 = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("אין חיבור לספק. הספר ממשיך לעבוד כרגיל")]
    NoNetwork,
    #[error("המפתח נדחה. יש לבדוק אותו בהגדרות")]
    KeyRejected,
    #[error("הדגם או הכתובת לא נמצאו")]
    NotFound,
    #[error("הספק מגביל את קצב הבקשות או שנגמרה היתרה")]
    RateLimited,
    #[error("הספק לא ענה בזמן. לא נשמר דבר")]
    Timeout,
    #[error("המודל החזיר תשובה שאי אפשר לבדוק, ולכן היא לא מוצגת")]
    BadReply,
    #[error("הדגם הזה לא מתאים. יש לבחור דגם שתומך בכלים")]
    NoTools,
    #[error("הספק החזיר שגיאה {0}. כדאי לנסות שוב מאוחר יותר")]
    Status(u16),
    #[error("הספק הפנה לכתובת אחרת, ולכן הבקשה נעצרה")]
    Redirected,
    #[error("כתובת השרת אינה תקינה: נדרש https, ו-http מותר רק לשרת במחשב הזה")]
    BadUrl,
    #[error("הבקשה נעצרה כי נמצא בה {0} מהספר. דבר לא נשלח")]
    Blocked(Leak),
    #[error("לא הוגדרו שרת ודגם. מגדירים אותם עם ai settings")]
    NotConfigured,
    #[error("לא ניתנה הסכמה לשלוח את נתוני העסק לשרת הזה (ai settings --cloud on)")]
    NoConsent,
    #[error("לא נשמר מפתח לשרת הזה (ai key)")]
    NoKey,
    #[error("הריצה הגיעה לתקרת הטוקנים שלה ונעצרה")]
    RunCap,
    #[error("נוצלה תקרת הטוקנים החודשית")]
    MonthCap,
    #[error("הריצה נעצרה")]
    Stopped,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A provider's base address, such as `https://host/v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    base: String,
    local: bool,
}

impl Endpoint {
    /// `https` anywhere, `http` only to this computer.
    pub fn parse(address: &str) -> Result<Self, AiError> {
        let base = address.trim().trim_end_matches('/');
        let uri: Uri = base.parse().map_err(|_| AiError::BadUrl)?;
        let authority = uri.authority().ok_or(AiError::BadUrl)?;
        // A name before `@` makes an address read as one host and reach another.
        if authority.as_str().contains('@') || uri.query().is_some() || base.contains('#') {
            return Err(AiError::BadUrl);
        }
        let host = authority.host().trim_matches(['[', ']']);
        let local = host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        match uri.scheme_str() {
            Some("https") => {}
            Some("http") if local => {}
            _ => return Err(AiError::BadUrl),
        }
        Ok(Self {
            base: base.to_owned(),
            local,
        })
    }

    /// The address as it is used: trimmed, without a trailing slash.
    pub fn as_str(&self) -> &str {
        &self.base
    }

    pub fn is_local(&self) -> bool {
        self.local
    }
}

/// Never printed.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub connect: Duration,
    pub request: Duration,
    /// Before the one retry after a 429 or a 5xx.
    pub retry_pause: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            request: Duration::from_secs(120),
            retry_pause: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// A request the gate has checked. Only the gate makes one, so a transport cannot be used to
/// send anything else.
pub struct HttpRequest {
    method: Method,
    url: String,
    authorization: Option<String>,
    body: Vec<u8>,
    timeouts: Timeouts,
    local: bool,
}

impl HttpRequest {
    pub fn method(&self) -> Method {
        self.method
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Unreachable,
    Timeout,
    /// The reply stopped half way or is not HTTP.
    Broken,
}

pub trait Transport: Send {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError>;
}

struct HttpTransport;

impl Transport for HttpTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(request.timeouts.connect))
            .timeout_global(Some(request.timeouts.request))
            // A redirect would carry the key and the data to a server nobody chose.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false);
        // A proxy from the environment would take a local request off this computer.
        let config = if request.local {
            config.proxy(None)
        } else {
            config
        };
        let agent = ureq::Agent::new_with_config(config.build());
        let sent = match request.method {
            Method::Get => {
                let mut call = agent.get(&request.url);
                if let Some(value) = &request.authorization {
                    call = call.header("Authorization", value);
                }
                call.call()
            }
            Method::Post => {
                let mut call = agent
                    .post(&request.url)
                    .header("Content-Type", "application/json");
                if let Some(value) = &request.authorization {
                    call = call.header("Authorization", value);
                }
                call.send(&request.body[..])
            }
        };
        let mut response = sent.map_err(|error| match error {
            ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
                TransportError::Unreachable
            }
            ureq::Error::Timeout(_) => TransportError::Timeout,
            ureq::Error::Protocol(_) => TransportError::Broken,
            _ => TransportError::Unreachable,
        })?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_REPLY)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => TransportError::Timeout,
                _ => TransportError::Broken,
            })?;
        Ok(HttpResponse { status, body })
    }
}

/// A tool the model asked for. `arguments` is JSON text, not yet checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// The tokens a request cost, as the provider counted them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

/// What the model answered. Its text holds tokens, not names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    content: Option<String>,
    calls: Vec<ToolCall>,
    usage: Option<Usage>,
}

impl Reply {
    /// `None` when the provider did not say.
    pub fn usage(&self) -> Option<Usage> {
        self.usage
    }

    pub fn content(&self) -> Option<&str> {
        self.content.as_deref()
    }

    pub fn calls(&self) -> &[ToolCall] {
        &self.calls
    }

    pub(crate) fn message(&self) -> Value {
        let mut message = json!({ "role": "assistant", "content": self.content });
        if !self.calls.is_empty() {
            message["tool_calls"] = self
                .calls
                .iter()
                .map(|call| {
                    json!({ "id": call.id, "type": "function", "function": {
                        "name": call.name, "arguments": call.arguments,
                    }})
                })
                .collect();
        }
        message
    }

    fn parse(body: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(body).ok()?;
        let choice = value.get("choices")?.get(0)?;
        if choice.get("finish_reason").and_then(Value::as_str) == Some("length") {
            return None;
        }
        let message = choice.get("message")?;
        let content = message
            .get("content")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned);
        let text = |value: &Value, key: &str| value.get(key)?.as_str().map(str::to_owned);
        let calls = match message.get("tool_calls") {
            None | Some(Value::Null) => Vec::new(),
            Some(calls) => calls
                .as_array()?
                .iter()
                .map(|call| {
                    let function = call.get("function")?;
                    Some(ToolCall {
                        id: text(call, "id")?,
                        name: text(function, "name")?,
                        arguments: text(function, "arguments")?,
                    })
                })
                .collect::<Option<_>>()?,
        };
        let count = |key: &str| value.get("usage")?.get(key)?.as_u64();
        let usage = count("prompt_tokens")
            .zip(count("completion_tokens"))
            .map(|(input, output)| Usage { input, output });
        (content.is_some() || !calls.is_empty()).then_some(Self {
            content,
            calls,
            usage,
        })
    }
}

pub struct Gate {
    endpoint: Endpoint,
    model: String,
    key: Option<ApiKey>,
    timeouts: Timeouts,
    transport: Box<dyn Transport>,
}

impl Gate {
    pub fn new(endpoint: Endpoint, model: impl Into<String>, key: Option<ApiKey>) -> Self {
        Self::with_transport(endpoint, model, key, Box::new(HttpTransport))
    }

    /// For a scripted provider: the checks are the same, only the wire differs.
    pub fn with_transport(
        endpoint: Endpoint,
        model: impl Into<String>,
        key: Option<ApiKey>,
        transport: Box<dyn Transport>,
    ) -> Self {
        Self {
            endpoint,
            model: model.into(),
            key,
            timeouts: Timeouts::default(),
            transport,
        }
    }

    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// Sends a request, unless anything of the book is in it.
    pub fn send(&self, outbound: &Outbound) -> Result<Reply, AiError> {
        let body = outbound.body(&self.model).to_string().into_bytes();
        let written: Value = serde_json::from_slice(&body).map_err(|_| AiError::BadReply)?;
        if let Some(leak) = outbound.secrets().find(&written) {
            return Err(AiError::Blocked(leak));
        }
        let response = self.exchange(Method::Post, "/chat/completions", body)?;
        if response.status == 400 && outbound.has_tools() && refuses_tools(&response.body) {
            return Err(AiError::NoTools);
        }
        check_status(response.status)?;
        Reply::parse(&response.body).ok_or(AiError::BadReply)
    }

    /// Asks for the list of models, which sends nothing of any book.
    pub fn check_connection(&self) -> Result<(), AiError> {
        let response = self.exchange(Method::Get, "/models", Vec::new())?;
        check_status(response.status)
    }

    fn exchange(&self, method: Method, path: &str, body: Vec<u8>) -> Result<HttpResponse, AiError> {
        let request = HttpRequest {
            method,
            url: format!("{}{path}", self.endpoint.base),
            authorization: self.key.as_ref().map(|key| format!("Bearer {}", key.0)),
            body,
            timeouts: self.timeouts,
            local: self.endpoint.local,
        };
        let send = || {
            self.transport.send(&request).map_err(|error| match error {
                TransportError::Unreachable => AiError::NoNetwork,
                TransportError::Timeout => AiError::Timeout,
                TransportError::Broken => AiError::BadReply,
            })
        };
        let first = send()?;
        if first.status != 429 && first.status < 500 {
            return Ok(first);
        }
        std::thread::sleep(self.timeouts.retry_pause);
        send()
    }
}

fn check_status(status: u16) -> Result<(), AiError> {
    match status {
        200..=299 => Ok(()),
        300..=399 => Err(AiError::Redirected),
        401 | 403 => Err(AiError::KeyRejected),
        404 => Err(AiError::NotFound),
        429 => Err(AiError::RateLimited),
        _ => Err(AiError::Status(status)),
    }
}

/// How servers such as Ollama say that a model cannot call tools.
fn refuses_tools(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body).to_lowercase();
    text.contains("tool") && text.contains("support")
}
