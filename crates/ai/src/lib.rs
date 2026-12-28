//! Transport-level types shared by every provider adapter.

pub mod anthropic;
pub mod chat;
pub mod decode;
pub mod error;
pub mod gemini;
pub mod http;
pub mod public;
pub mod responses;
pub mod sse;
pub mod transport;

pub use chat::{Chat, plain};
pub use decode::{Decoder, Finished, Protocol, Request, StreamEvent, decode, http_error, passing};
pub use error::{LlmError, LlmErrorKind, Message};
pub use http::ReqwestTransport;
pub use sse::SseLines;
pub use transport::{Body, HttpRequest, HttpResponse, Transport};
