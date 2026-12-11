//! HTTP/2: a hop over a connection that chose `h2` from the ALPN list.
//!
//! Why a second transport exists: `ureq` 3 speaks HTTP/1.1 only, so a server
//! that answers `h2` to a modern client cannot be reached at all through it.
//! This module offers `h2` then `http/1.1` in the handshake and drives the
//! `h2` client when the server picks `h2`. It answers **one hop**; the redirect,
//! cookie and deadline rules stay in [`crate::UreqFetcher`], which asks here
//! only for the bytes of a single request.
//!
//! Two things outlive one request, and both are the point of keeping a client
//! on the fetcher rather than building one per call:
//!
//! - The ALPN result per authority: a server that answered `http/1.1` is not
//!   probed again, so an HTTP/1.1 site pays one extra handshake in total rather
//!   than one per request.
//! - The connection itself: a second request to the same authority reuses the
//!   open connection, which is what HTTP/2 exists for (one handshake, many
//!   streams). A pooled connection that has gone away is dropped and the request
//!   is retried once **only** when repeating it cannot change the outcome
//!   (`GET`, `HEAD`, `OPTIONS`); a `POST` reports the failure instead of risking
//!   a second write.
//!
//! TLS validation is the same as the HTTP/1.1 path — the platform's webpki
//! roots plus any root the caller added. A certificate error is a transport
//! error here too; it is never downgraded to a retry over another protocol.
//!
//! Not covered: h2 for a streaming body ([`crate::UreqFetcher::open`], SSE,
//! downloads), server push, and HTTP/3. The connection pool keeps one
//! connection per authority and never closes it early: it ends when the server
//! does or the client is dropped.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(feature = "ureq")]
use crate::doh::DohResolver;
use crate::fetcher::{FetchError, Method};

/// One hop's answer, with the body already read out of its data frames.
#[derive(Debug, Clone)]
pub struct HopResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The HTTP/2 client: the ALPN policy, the async runtime the connection runs
/// on, the authorities already known to prefer HTTP/1.1, and the live
/// connection of each authority that speaks HTTP/2.
///
/// The runtime is a single-threaded one driven per request. The engine is a
/// blocking caller and stays one: a spawned connection task only makes progress
/// while a request blocks on the runtime, so nothing here leaves a thread
/// running on its own.
pub struct Http2Client {
    config: Arc<rustls::ClientConfig>,
    runtime: tokio::runtime::Runtime,
    plain: Mutex<HashSet<String>>,
    pool: Mutex<HashMap<String, h2::client::SendRequest<bytes::Bytes>>>,
    /// The name resolver, when a DoH endpoint is configured. The socket goes to
    /// the address it answers; the TLS name stays the origin's (ADR 0063).
    #[cfg(feature = "ureq")]
    doh: Option<DohResolver>,
}

impl Http2Client {
    /// A client over the platform roots, offering `h2` first.
    pub fn new() -> Self {
        Self::build(None).expect("the ring provider supports the default TLS versions")
    }

    /// The same, also trusting `der` (an enterprise root, or a test server).
    /// Trust is added, never relaxed: an unknown certificate still fails.
    pub fn with_extra_root_der(der: Vec<u8>) -> Result<Self, FetchError> {
        Self::build(Some(der))
    }

    fn build(extra_root: Option<Vec<u8>>) -> Result<Self, FetchError> {
        let config = build_config(extra_root)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("swiftforge-http2")
            .enable_all()
            .build()
            .map_err(|e| FetchError::Transport(format!("no async runtime: {e}")))?;
        Ok(Self {
            config,
            runtime,
            plain: Mutex::new(HashSet::new()),
            pool: Mutex::new(HashMap::new()),
            #[cfg(feature = "ureq")]
            doh: None,
        })
    }

    /// The same client, with a name resolver in front of its dials.
    #[cfg(feature = "ureq")]
    pub(crate) fn with_parts(
        extra_root: Option<Vec<u8>>,
        doh: Option<DohResolver>,
    ) -> Result<Self, FetchError> {
        let mut client = Self::build(extra_root)?;
        client.doh = doh;
        Ok(client)
    }

    /// Send one request over HTTP/2.
    ///
    /// `Ok(None)` means the server did not select `h2` — the caller must send
    /// the request over HTTP/1.1 instead. `Err` is a real failure of a server
    /// that did select `h2`, and is not retried over another protocol:
    /// silently answering from one would hide the defect.
    pub fn request(
        &self,
        url: &str,
        method: Method,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<Option<HopResponse>, FetchError> {
        let parsed = url::Url::parse(url).map_err(|e| FetchError::BadUrl(e.to_string()))?;
        if parsed.scheme() != "https" {
            return Ok(None);
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| FetchError::BadUrl(format!("{url} has no host")))?
            .to_string();
        let port = parsed.port_or_known_default().unwrap_or(443);
        let target = match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_string(),
        };
        let authority = format!("{host}:{port}");
        if self
            .plain
            .lock()
            .map(|seen| seen.contains(&authority))
            .unwrap_or(false)
        {
            return Ok(None);
        }

        let uri = format!("https://{authority}{target}");
        let method = method.as_str();
        let body = body.unwrap_or(&[]);
        // Repeating a write on a fresh connection could duplicate it; a read
        // cannot. Only the reads get the retry a stale pool entry needs.
        let safe_to_retry = matches!(method, "GET" | "HEAD" | "OPTIONS");

        let pooled = self
            .pool
            .lock()
            .ok()
            .and_then(|pool| pool.get(&authority).cloned());
        if let Some(sender) = pooled {
            // `drive` answers the future's own result, so the two layers are
            // flattened: a timeout and a protocol error are both failures here.
            let answer = self
                .drive(exchange(sender, &uri, method, headers, body), timeout)
                .and_then(|answer| answer);
            match answer {
                Ok(response) => return Ok(Some(response)),
                Err(e) => {
                    // The connection a server closed (GOAWAY, a restart) is
                    // still in the map; forget it so the next request dials.
                    if let Ok(mut pool) = self.pool.lock() {
                        pool.remove(&authority);
                    }
                    if !safe_to_retry {
                        return Err(e);
                    }
                }
            }
        }

        // A configured resolver decides the address; without one the dial
        // keeps the socket API's own lookup, which tries every address.
        #[cfg(feature = "ureq")]
        let address = match &self.doh {
            Some(resolver) => Some(
                *resolver
                    .lookup(&host, port)?
                    .first()
                    .ok_or_else(|| FetchError::Transport(format!("{host} has no address")))?,
            ),
            None => None,
        };
        #[cfg(not(feature = "ureq"))]
        let address = None;

        let config = Arc::clone(&self.config);
        let connected = self
            .drive(
                connect_and_ask(config, &host, port, address, &uri, method, headers, body),
                timeout,
            )
            .and_then(|connected| connected)?;
        match connected {
            Some((sender, response)) => {
                if let Ok(mut pool) = self.pool.lock() {
                    pool.insert(authority, sender);
                }
                Ok(Some(response))
            }
            None => {
                if let Ok(mut seen) = self.plain.lock() {
                    seen.insert(authority);
                }
                Ok(None)
            }
        }
    }

    /// Run one future on the client's runtime, under `timeout` when the caller
    /// named one. A timeout is the same answer the HTTP/1.1 path gives.
    fn drive<F>(&self, future: F, timeout: Option<Duration>) -> Result<F::Output, FetchError>
    where
        F: Future,
    {
        match timeout {
            Some(limit) => self
                .runtime
                .block_on(async { tokio::time::timeout(limit, future).await })
                .map_err(|_| FetchError::Timeout),
            None => Ok(self.runtime.block_on(future)),
        }
    }
}

impl Default for Http2Client {
    fn default() -> Self {
        Self::new()
    }
}

/// The root store plus the ALPN list. `h2` is offered first: a server that
/// supports both should speak the newer protocol.
fn build_config(extra_root: Option<Vec<u8>>) -> Result<Arc<rustls::ClientConfig>, FetchError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(der) = extra_root {
        roots
            .add(rustls::pki_types::CertificateDer::from(der))
            .map_err(|e| FetchError::Transport(format!("unusable root certificate: {e}")))?;
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| FetchError::Transport(format!("tls versions: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    // Session resumption: a second connection to the same authority offers the
    // ticket the first one stored, which saves a full handshake on every later
    // visit. rustls keeps an in-memory store by default, so this was already
    // happening through the shared `ClientConfig`; it is set here so that it is
    // a decision in this file rather than a property of the default, and the
    // bound is stated (`tests/tls_resumption.rs` observes the server's answer).
    config.resumption = rustls::client::Resumption::in_memory_sessions(256);
    Ok(Arc::new(config))
}

fn transport(e: impl std::fmt::Display) -> FetchError {
    FetchError::Transport(format!("http/2: {e}"))
}

/// The request head both paths send. Hop-by-hop headers are forbidden in
/// HTTP/2 and belong to the HTTP/1.1 transport; the engine never sets one, but
/// a caller that does must not turn into a protocol error.
fn build_request(
    uri: &str,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<http::Request<()>, FetchError> {
    let http_method =
        http::Method::from_bytes(method.as_bytes()).map_err(|e| transport(e.to_string()))?;
    let mut builder = http::Request::builder().method(http_method).uri(uri);
    for (name, value) in headers {
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade"
        ) {
            continue;
        }
        builder = builder.header(name.as_str(), value.as_str());
    }
    if !body.is_empty() && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-length")) {
        builder = builder.header("content-length", body.len());
    }
    builder.body(()).map_err(|e| transport(e.to_string()))
}

/// Handshake, ask, and read one response to its end.
///
/// `Ok(None)` is an ALPN result that is not `h2`: the connection is dropped
/// unread, because HTTP/1.1 needs the socket from its start.
async fn connect_and_ask(
    config: Arc<rustls::ClientConfig>,
    host: &str,
    port: u16,
    address: Option<std::net::SocketAddr>,
    uri: &str,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Option<(h2::client::SendRequest<bytes::Bytes>, HopResponse)>, FetchError> {
    // The TLS name is `host` in both cases: a resolved address decides where
    // the socket goes, never what the certificate must name.
    let tcp = match address {
        Some(address) => tokio::net::TcpStream::connect(address)
            .await
            .map_err(|e| FetchError::Transport(format!("connect {address}: {e}")))?,
        None => tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|e| FetchError::Transport(format!("connect {host}:{port}: {e}")))?,
    };
    let _ = tcp.set_nodelay(true);
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| FetchError::BadUrl(format!("{host} is not a server name")))?;
    let tls = tokio_rustls::TlsConnector::from(config)
        .connect(server_name, tcp)
        .await
        .map_err(|e| FetchError::Transport(format!("tls: {e}")))?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2".as_ref()) {
        return Ok(None);
    }

    let (sender, connection) = h2::client::handshake(tls).await.map_err(transport)?;
    // The connection future drives framing for both directions; it ends when
    // the socket closes or the peer sends GOAWAY. It runs only while a request
    // blocks on the runtime, which is why the client keeps the runtime alive.
    tokio::spawn(async move {
        let _ = connection.await;
    });

    let response = exchange(sender.clone(), uri, method, headers, body).await?;
    Ok(Some((sender, response)))
}

/// Send one request over an open connection and read its answer.
async fn exchange(
    mut sender: h2::client::SendRequest<bytes::Bytes>,
    uri: &str,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<HopResponse, FetchError> {
    let request = build_request(uri, method, headers, body)?;
    let (response, mut send) = sender
        .send_request(request, body.is_empty())
        .map_err(transport)?;
    if !body.is_empty() {
        send.send_data(bytes::Bytes::copy_from_slice(body), true)
            .map_err(transport)?;
    }

    let response = response.await.map_err(transport)?;
    let status = response.status().as_u16();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let mut recv = response.into_body();
    let mut out = Vec::new();
    while let Some(chunk) = recv.data().await {
        let chunk = chunk.map_err(transport)?;
        // Flow control only moves when the reader says it has taken the bytes.
        let _ = recv.flow_control().release_capacity(chunk.len());
        out.extend_from_slice(&chunk);
    }
    Ok(HopResponse {
        status,
        headers,
        body: out,
    })
}
