use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt};

use crate::error::{LlmError, LlmErrorKind};
use crate::public;
use crate::transport::{Body, HttpRequest, HttpResponse, Transport};

/// The real network transport. HTTP status codes are not errors here, and no redirect is followed.
pub struct ReqwestTransport {
    client: reqwest::Client,
    /// It only goes to the open net.
    public: bool,
}

impl ReqwestTransport {
    /// A client that reads the proxy settings of the process environment, as people behind a
    /// company proxy need.
    pub fn new() -> Result<Self, LlmError> {
        ReqwestTransport::with(configured())
    }

    /// A client for pages that nobody has set up, which reaches the public web alone, see [`public`]. It asks no
    /// proxy: that would find the address of a name by itself, and nobody would see where it leads.
    pub fn public() -> Result<Self, LlmError> {
        let mut transport = ReqwestTransport::with(guarded())?;
        transport.public = true;
        Ok(transport)
    }

    fn with(builder: reqwest::ClientBuilder) -> Result<Self, LlmError> {
        let client = builder
            .build()
            .map_err(|e| LlmError::new(LlmErrorKind::Rejected, format!("cannot build HTTP client: {e}")))?;
        Ok(ReqwestTransport { client, public: false })
    }
}

/// Everything the client is built with, but for the proxy. A redirect is not followed: the keys
/// of some providers go in headers that would be sent on to the other host. It comes back as the
/// status it is.
fn configured() -> reqwest::ClientBuilder {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
}

fn guarded() -> reqwest::ClientBuilder {
    configured().no_proxy().https_only(true).dns_resolver(public::Public)
}

/// What TLS says of a certificate it does not accept, and that a name leads to no public address. The error of the
/// request does not repeat it.
fn refusal(e: &reqwest::Error) -> Option<String> {
    let first = std::error::Error::source(e);
    std::iter::successors(first, |link| link.source())
        .map(ToString::to_string)
        .find(|said| said.starts_with("invalid peer certificate") || said == public::NOT_PUBLIC)
}

fn map_error(e: reqwest::Error) -> LlmError {
    if let Some(why) = refusal(&e) {
        return LlmError::new(LlmErrorKind::Rejected, why); // the next try would get the same one
    }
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
            if self.public {
                let refused = |why: String| LlmError::new(LlmErrorKind::Rejected, why);
                let page = public::address(&request.url).map_err(refused)?;
                // nobody looks for the address of one that stands there
                if public::literal(&page).is_some_and(public::is_near) {
                    return Err(refused(public::NOT_PUBLIC.into()));
                }
            }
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

    /// On loopback only: a server that sends every request elsewhere, and the place it names. The
    /// client is the shipped one but for the proxy: a proxy set in the environment of the test
    /// would get the request instead of the loopback server, and that is a host outside.
    #[tokio::test]
    async fn a_redirect_comes_back_as_its_status_and_is_not_followed() {
        use std::io::{ErrorKind, Read, Write};
        use std::net::TcpListener;
        let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let target = format!("http://{}/v1", elsewhere.local_addr().unwrap());
        let first = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", first.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            // the client connects before `send` returns; if it fails first the test ends there
            let (mut stream, _) = first.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            let (mut seen, mut buffer) = (Vec::new(), [0u8; 1024]);
            while !seen.windows(4).any(|end| end == b"\r\n\r\n") {
                let n = stream.read(&mut buffer).unwrap();
                if n == 0 {
                    break;
                }
                seen.extend_from_slice(&buffer[..n]);
            }
            let answer =
                format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let request = HttpRequest {
            method: "GET",
            url,
            headers: vec![("x-api-key".into(), "k".into())],
            body: None,
            timeout: Duration::from_secs(5), // a redirect that is followed waits there for this long
        };
        let transport = ReqwestTransport::with(configured().no_proxy()).unwrap();
        let response = transport.send(request).await.unwrap();
        assert_eq!(response.status, 302);
        server.join().unwrap();
        match elsewhere.accept() {
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            other => panic!("the redirect was followed: {other:?}"),
        }
    }

    /// A name that leads to this computer. Only the search for its address is left to find that out here: the
    /// address of the page is not looked at.
    #[tokio::test]
    async fn a_name_that_leads_inside_is_not_connected_to() {
        use std::io::ErrorKind;
        let inside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        inside.set_nonblocking(true).unwrap();
        let port = inside.local_addr().unwrap().port();
        let request = |url: String| HttpRequest {
            method: "GET",
            url,
            headers: vec![],
            body: None,
            timeout: Duration::from_secs(5),
        };
        let blind = ReqwestTransport::with(guarded()).unwrap();
        let public = ReqwestTransport::public().unwrap();
        for (transport, url) in [
            (&blind, format!("https://localhost:{port}/")),
            (&public, format!("https://localhost:{port}/")),
            (&public, format!("https://127.0.0.1:{port}/")),
            (&public, format!("http://127.0.0.1:{port}/")),
        ] {
            let refused = transport.send(request(url.clone())).await.err().expect(&url);
            assert_eq!(refused.message, public::NOT_PUBLIC, "{url}");
            assert_eq!(refused.kind, LlmErrorKind::Rejected);
        }
        match inside.accept() {
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            other => panic!("it was reached: {other:?}"),
        }
    }

    /// A server on loopback that shows a self-signed certificate. It has no key for it: a client
    /// looks at the certificate before the signature, so the first flight of TLS 1.2 is enough.
    fn untrusted_server() -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        fn message(kind: u8, body: &[u8]) -> Vec<u8> {
            let size = (body.len() as u32).to_be_bytes();
            [&[kind], &size[1..], body].concat()
        }
        const CERTIFICATE: &[u8] = include_bytes!("../tests/fixtures/self_signed.der");
        // version, random, no session, ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, no compression
        let hello = [&[3, 3][..], &[7; 32], &[0, 0xc0, 0x2b, 0]].concat();
        let certificate = message(0, CERTIFICATE)[1..].to_vec(); // behind its length, as the list is
        let certificates = message(0, &certificate)[1..].to_vec();
        // the curve x25519, a point, and a signature that is none
        let key = [&[3, 0, 0x1d, 32][..], &[9; 32], &[4, 3, 0, 2, 0, 0]].concat();
        let flight = [
            message(2, &hello),
            message(11, &certificates),
            message(12, &key),
            message(14, &[]),
        ]
        .concat();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buffer = [0u8; 4096];
            assert!(stream.read(&mut buffer).unwrap() > 0, "the client says hello");
            let size = (flight.len() as u16).to_be_bytes();
            stream.write_all(&[&[22, 3, 3][..], &size, &flight].concat()).unwrap();
            while stream.read(&mut buffer).is_ok_and(|n| n > 0) {} // its alert
        });
        (url, server)
    }

    #[tokio::test]
    async fn a_certificate_that_is_not_trusted_is_refused_for_good_and_named() {
        let (url, server) = untrusted_server();
        let request = HttpRequest {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(5),
        };
        let transport = ReqwestTransport::with(configured().no_proxy()).unwrap();
        let error = transport.send(request).await.err().expect("no answer");
        server.join().unwrap();
        assert!(
            error.message.starts_with("invalid peer certificate: "),
            "{}",
            error.message
        );
        assert_eq!(error.kind, LlmErrorKind::Rejected);
    }

    #[tokio::test]
    async fn a_refused_connection_may_be_tried_again() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let request = HttpRequest {
            method: "GET",
            url: format!("https://{closed}/v1"),
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(5),
        };
        let transport = ReqwestTransport::with(configured().no_proxy()).unwrap();
        let error = transport.send(request).await.err().expect("no answer");
        assert_eq!(error.kind, LlmErrorKind::Unavailable);
    }
}
