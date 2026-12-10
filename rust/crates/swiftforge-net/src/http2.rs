//! HTTP/2: a hop over a connection that chose `h2` from the ALPN list.
//!
//! Why a second transport exists: `ureq` 3 speaks HTTP/1.1 only, so a server
//! that answers `h2` to a modern client cannot be reached at all through it.
//! This module offers `h2` then `http/1.1` in the handshake and drives the
//! `h2` client when the server picks `h2`. It answers **one hop**; the redirect,
//! cookie and deadline rules stay in [`crate::UreqFetcher`], which asks here
//! only for the bytes of a single request.
//!
//! The ALPN result is remembered per authority: a server that answered
//! `http/1.1` is not probed again, so an HTTP/1.1 site pays one extra
//! handshake in total rather than one per request.
//!
//! TLS validation is the same as the HTTP/1.1 path — the platform's webpki
//! roots plus any root the caller added. A certificate error is a transport
//! error here too; it is never downgraded to a retry over another protocol.
//!
//! Not covered: h2 for a streaming body ([`crate::UreqFetcher::open`], SSE,
//! downloads), server push, and HTTP/3.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::fetcher::{FetchError, Method};

/// One hop's answer, with the body already read out of its data frames.
#[derive(Debug, Clone)]
pub struct HopResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The HTTP/2 client: the ALPN policy, the async runtime the connection runs
/// on, and the set of authorities already known to prefer HTTP/1.1.
///
/// The runtime is a single-threaded one driven per request. The engine is a
/// blocking caller and stays one: nothing here leaves a background thread
/// running once a response is in hand.
pub struct Http2Client {
    config: Arc<rustls::ClientConfig>,
    runtime: tokio::runtime::Runtime,
    plain: Mutex<HashSet<String>>,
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
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| FetchError::Transport(format!("no async runtime: {e}")))?;
        Ok(Self {
            config,
            runtime,
            plain: Mutex::new(HashSet::new()),
        })
    }

    /// Send one request over HTTP/2.
    ///
    /// `Ok(None)` means the server did not select `h2` — the caller must send
    /// the request over HTTP/1.1 instead. `Err` is a real failure of a server
    /// that did select `h2`, and is not retried: silently answering from
    /// another protocol would hide the defect.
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

        let config = Arc::clone(&self.config);
        let uri = format!("https://{authority}{target}");
        let method = method.as_str().to_string();
        let headers = headers.to_vec();
        let body = body.unwrap_or(&[]).to_vec();
        let hop = speak(config, host, port, uri, method, headers, body);

        let answer = match timeout {
            Some(limit) => self
                .runtime
                .block_on(async { tokio::time::timeout(limit, hop).await })
                .map_err(|_| FetchError::Timeout)?,
            None => self.runtime.block_on(hop),
        }?;

        match answer {
            Some(response) => Ok(Some(response)),
            None => {
                if let Ok(mut seen) = self.plain.lock() {
                    seen.insert(authority);
                }
                Ok(None)
            }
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
    Ok(Arc::new(config))
}

fn transport(e: impl std::fmt::Display) -> FetchError {
    FetchError::Transport(format!("http/2: {e}"))
}

/// Handshake, ask, and read one response to its end.
///
/// `Ok(None)` is an ALPN result that is not `h2`: the connection is dropped
/// unread, because HTTP/1.1 needs the socket from its start.
async fn speak(
    config: Arc<rustls::ClientConfig>,
    host: String,
    port: u16,
    uri: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) -> Result<Option<HopResponse>, FetchError> {
    let tcp = tokio::net::TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| FetchError::Transport(format!("connect {host}:{port}: {e}")))?;
    let _ = tcp.set_nodelay(true);
    let server_name = rustls::pki_types::ServerName::try_from(host.clone())
        .map_err(|_| FetchError::BadUrl(format!("{host} is not a server name")))?;
    let tls = tokio_rustls::TlsConnector::from(config)
        .connect(server_name, tcp)
        .await
        .map_err(|e| FetchError::Transport(format!("tls: {e}")))?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2".as_ref()) {
        return Ok(None);
    }

    let (mut send_request, connection) = h2::client::handshake(tls).await.map_err(transport)?;
    // The connection future drives framing for both directions; it ends when
    // the socket closes or the peer sends GOAWAY.
    tokio::spawn(async move {
        let _ = connection.await;
    });

    let http_method =
        http::Method::from_bytes(method.as_bytes()).map_err(|e| transport(e.to_string()))?;
    let mut builder = http::Request::builder().method(http_method).uri(uri);
    for (name, value) in &headers {
        // Hop-by-hop headers are forbidden in HTTP/2 and are for the
        // HTTP/1.1 transport anyway; the engine never sets one, but a caller
        // that does must not turn into a protocol error.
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
    let request = builder.body(()).map_err(|e| transport(e.to_string()))?;

    let (response, mut send) = send_request
        .send_request(request, body.is_empty())
        .map_err(transport)?;
    if !body.is_empty() {
        send.send_data(bytes::Bytes::from(body), true)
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
    Ok(Some(HopResponse {
        status,
        headers,
        body: out,
    }))
}
