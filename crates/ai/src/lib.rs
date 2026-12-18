//! Transport-level types shared by every provider adapter.

pub mod error;
pub mod http;
pub mod transport;

pub use error::{LlmError, LlmErrorKind, Message};
pub use http::ReqwestTransport;
pub use transport::{Body, HttpRequest, HttpResponse, Transport};
