use std::fmt;
use std::time::Duration;

/// A chat-completions style message, including the `_extras` key.
pub type Message = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmErrorKind {
    /// The provider could not be reached; retrying may work.
    Unavailable,
    /// The provider or the request was refused; retrying will not help.
    Rejected,
    /// The turn was cancelled.
    Interrupted,
}

#[derive(Debug, Clone)]
pub struct LlmError {
    pub kind: LlmErrorKind,
    pub status: Option<u16>,
    pub retry_after: Option<Duration>,
    pub message: String,
    pub partial: Option<Message>,
}

impl LlmError {
    pub fn new(kind: LlmErrorKind, message: impl Into<String>) -> Self {
        LlmError {
            kind,
            status: None,
            retry_after: None,
            message: message.into(),
            partial: None,
        }
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LlmError {}

impl From<LlmError> for waja_util::Error {
    fn from(e: LlmError) -> Self {
        match e.kind {
            LlmErrorKind::Unavailable => waja_util::Error::Unavailable(e.message),
            LlmErrorKind::Rejected => waja_util::Error::Runtime(e.message),
            LlmErrorKind::Interrupted => waja_util::Error::Interrupted {
                partial: e.partial.map(serde_json::Value::Object),
            },
        }
    }
}
