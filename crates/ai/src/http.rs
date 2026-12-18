use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt};

use crate::error::{LlmError, LlmErrorKind};
use crate::transport::{HttpRequest, HttpResponse, Transport};

/// The real network transport. HTTP status codes are not errors here.
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new() -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| LlmError::new(LlmErrorKind::Rejected, format!("cannot build HTTP client: {e}")))?;
        Ok(ReqwestTransport { client })
    }
}

fn map_error(e: reqwest::Error) -> LlmError {
    let kind = if e.is_builder() {
        LlmErrorKind::Rejected
    } else {
        LlmErrorKind::Unavailable
    };
    LlmError::new(kind, e.without_url().to_string())
}

impl Transport for ReqwestTransport {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        async move {
            let method = reqwest::Method::from_bytes(request.method.as_bytes())
                .map_err(|e| LlmError::new(LlmErrorKind::Rejected, format!("bad HTTP method: {e}")))?;
            let mut builder = self.client.request(method, &request.url);
            for (name, value) in &request.headers {
                builder = builder.header(name, value);
            }
            if let Some(body) = request.body {
                builder = builder.body(body);
            }
            let response = tokio::time::timeout(request.timeout, builder.send())
                .await
                .map_err(|_| LlmError::new(LlmErrorKind::Unavailable, "request timed out"))?
                .map_err(map_error)?;
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
                .collect();
            let body = response
                .bytes_stream()
                .map(|chunk| chunk.map(|b| b.to_vec()).map_err(map_error))
                .boxed_local();
            Ok(HttpResponse { status, headers, body })
        }
        .boxed_local()
    }
}
