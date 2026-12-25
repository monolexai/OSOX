use std::fmt;
use std::io;
use std::ops::Deref;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetworkFailureKind {
    Connect,
    Timeout,
    ResponseRead,
}

#[derive(Clone, serde::Serialize)]
pub struct ProviderError {
    http_status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
}

#[derive(Clone)]
pub struct ModelMessage {
    text: String,
    detail: Option<String>,
    network_failure: Option<NetworkFailureKind>,
    http_status: Option<u16>,
    provider_error: Option<ProviderError>,
}

impl ModelMessage {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: None,
            network_failure: None,
            http_status: None,
            provider_error: None,
        }
    }

    pub fn with_detail(text: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: Some(detail.into()),
            network_failure: None,
            http_status: None,
            provider_error: None,
        }
    }

    pub fn network_failure(&self) -> Option<NetworkFailureKind> {
        self.network_failure
    }
    pub fn http_status(&self) -> Option<u16> { self.http_status }
    pub(crate) fn with_http_status(mut self, status: u16) -> Self {
        self.http_status = (100..=599).contains(&status).then_some(status);
        self
    }

    pub fn provider_error(&self) -> Option<&ProviderError> {
        self.provider_error.as_ref()
    }

    #[cfg(feature = "async-transport")]
    pub(crate) fn from_provider_rejection(
        status: u16,
        code: Option<String>,
        request_id: Option<String>,
    ) -> Self {
        let mut message = Self::new(format!("provider HTTP status {status}")).with_http_status(status);
        if code.is_some() || request_id.is_some() {
            message.provider_error = Some(ProviderError { http_status: status, code, request_id });
        }
        message
    }

    #[cfg(feature = "async-transport")]
    pub(crate) fn from_network_failure(kind: NetworkFailureKind, place: &str) -> Self {
        let text = match kind {
            NetworkFailureKind::Connect => format!("no answer from {place} (connection error)"),
            NetworkFailureKind::Timeout => "provider transport timeout".into(),
            NetworkFailureKind::ResponseRead => "provider network error while reading response".into(),
        };
        Self { text, detail: None, network_failure: Some(kind), http_status: None, provider_error: None }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl fmt::Display for ModelMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for ModelMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            None => write!(f, "{:?}", self.text),
            Some(detail) => write!(
                f,
                "{:?} (+{} bytes of provider detail withheld)",
                self.text,
                detail.len()
            ),
        }
    }
}

impl Deref for ModelMessage {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl From<String> for ModelMessage {
    fn from(text: String) -> Self {
        Self::new(text)
    }
}

impl From<&str> for ModelMessage {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl PartialEq<str> for ModelMessage {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for ModelMessage {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<String> for ModelMessage {
    fn eq(&self, other: &String) -> bool {
        &self.text == other
    }
}

#[derive(Debug)]
pub enum Error {
    Deny(String),
    Model(ModelMessage),
    Custody(String),
    Usage(String),
    Io(String),
    Limited(String),
}

impl Error {
    pub fn http_status(&self) -> Option<u16> {
        match self { Self::Model(message)=>message.http_status(), _=>None }
    }
    pub fn provider_error(&self) -> Option<&ProviderError> {
        match self { Self::Model(message) => message.provider_error(), _ => None }
    }
    pub fn network_failure(&self) -> Option<NetworkFailureKind> {
        match self {
            Error::Model(message) => message.network_failure(),
            _ => None,
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Error::Model(message) => message.detail(),
            _ => None,
        }
    }

    pub(crate) fn worded(self, auth: &monolex_auth::RequestAuth, model: &str) -> Self {
        let Error::Model(message) = self else { return self };
        let text = match message.http_status {
            Some(status) if crate::errors::refuses_key(status, message.detail.as_deref().unwrap_or_default()) => auth.refused(),
            Some(status @ (404 | 410)) => format!("{} does not serve {model} (HTTP {status}). Choose another with /model", auth.provider_id),
            _ => {
                let key = auth.secret.as_ref().map(|key| key.expose());
                let Some(words) = message.detail.as_deref().and_then(|said| crate::errors::words(said, key)) else { return Error::Model(message) };
                let mark = message.text.rfind(" (").filter(|_| message.text.ends_with(')')).unwrap_or(message.text.len());
                let (what, judged) = message.text.split_at(mark);
                format!("{what}: “{words}”{judged}")
            }
        };
        Error::Model(ModelMessage { text, ..message })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Deny(s) | Error::Custody(s) | Error::Usage(s) | Error::Io(s) => {
                write!(f, "{s}")
            }
            Error::Model(message) => write!(f, "{message}"),
            Error::Limited(s)=>write!(f,"{s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<ureq::Error> for Error {
    fn from(e:ureq::Error)->Self {
        match e {
            ureq::Error::Status(code,response)=>{
                if !crate::errors::classifies_body(code) {
                    return Error::Model(crate::errors::from_status(code,""));
                }
                match crate::budget::read_text(response) {
                    Ok(body)=>Error::Model(crate::errors::from_status(code,&body)),
                    Err(Error::Limited(limit))=>Error::Limited(limit),
                    Err(_)=>Error::Model(crate::errors::unreadable_body(code)),
                }
            }
            other=>Error::Model(ModelMessage::new(other.to_string())),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<monolex_auth::Error> for Error {
    fn from(e: monolex_auth::Error) -> Self {
        match e {
            monolex_auth::Error::Deny(s) => Error::Deny(s),
            monolex_auth::Error::Model(s) => Error::Model(s.into()),
            monolex_auth::Error::Custody(s) => Error::Custody(s),
            monolex_auth::Error::Usage(s) => Error::Usage(s),
            monolex_auth::Error::Io(s) => Error::Io(s),
            monolex_auth::Error::Limited(s) => Error::Limited(s),
        }
    }
}

