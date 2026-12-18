use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt};

use crate::error::{LlmError, LlmErrorKind};
use crate::transport::{Body, HttpRequest, HttpResponse, Transport};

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

/// Bound every wait for the next chunk by `limit`. A silent stream yields one
/// `Unavailable` error ("request timed out") and then ends.
fn idle_limited(body: Body, limit: Duration) -> Body {
    futures_util::stream::unfold(Some(body), move |state| async move {
        let mut body = state?;
        match tokio::time::timeout(limit, body.next()).await {
            Ok(Some(item)) => Some((item, Some(body))),
            Ok(None) => None,
            Err(_) => Some((Err(LlmError::new(LlmErrorKind::Unavailable, "request timed out")), None)),
        }
    })
    .boxed_local()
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
            let body = idle_limited(body, request.timeout);
            Ok(HttpResponse { status, headers, body })
        }
        .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    fn chunk(n: u8) -> Result<Vec<u8>, LlmError> {
        Ok(vec![n])
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_stream_times_out_once_and_ends() {
        let silent = stream::iter([chunk(1)]).chain(stream::pending()).boxed_local();
        let mut body = idle_limited(silent, Duration::from_secs(10));
        assert_eq!(body.next().await.expect("chunk").expect("ok"), vec![1]);
        let err = body.next().await.expect("error item").expect_err("timeout");
        assert_eq!(err.kind, LlmErrorKind::Unavailable);
        assert_eq!(err.message, "request timed out");
        assert!(body.next().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn slow_but_steady_chunks_pass_through() {
        let limit = Duration::from_secs(10);
        let slow = stream::unfold(0u8, |n| async move {
            if n == 5 {
                return None;
            }
            tokio::time::sleep(Duration::from_secs(9)).await;
            Some((chunk(n), n + 1))
        })
        .boxed_local();
        let got: Vec<_> = idle_limited(slow, limit).collect().await;
        let bytes: Vec<u8> = got.into_iter().flat_map(|c| c.expect("ok")).collect();
        assert_eq!(bytes, vec![0, 1, 2, 3, 4]);
    }
}
