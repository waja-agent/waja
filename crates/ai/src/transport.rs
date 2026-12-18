use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use futures_util::stream::LocalBoxStream;

use crate::error::LlmError;

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Bounds three waits: connecting, the response headers, and the idle gap before each
    /// body chunk. It is not a limit on the whole response, which may stream for longer.
    pub timeout: Duration,
}

/// A response body as a stream of byte chunks.
pub type Body = LocalBoxStream<'static, Result<Vec<u8>, LlmError>>;

pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

pub trait Transport {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>>;
}
