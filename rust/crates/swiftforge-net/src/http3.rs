//! HTTP/3 over QUIC — an experiment behind the `http3` feature.
//!
//! Why it exists: HTTP/2 is one TCP connection multiplexed into streams, so a
//! lost packet stops every stream on it. HTTP/3 moves the same framing onto
//! QUIC, where streams are independent. A browser that never offers it pays an
//! extra round trip on servers that prefer it, which is most of the large ones.
//!
//! Scope of this module, and nothing more: one request on one connection, the
//! body read whole, no pooling, no server push, no 0-RTT, no connection
//! migration. That is the experiment the plan asked for — a working client, a
//! loopback proof and an honest list of what is absent — not a second transport
//! that the fetcher already trusts.
//!
//! Two decisions are deliberate:
//!
//! - `Ok(None)` means the server did not agree to `h3` in the handshake. The
//!   caller then uses HTTP/2 or HTTP/1.1; a server that speaks neither is an
//!   error, not a silent empty page.
//! - TLS validation is the HTTP/2 path's: the platform roots, plus any root the
//!   caller added. Nothing here relaxes a certificate check.
//!
//! The ALPN list contains `h3` alone: QUIC has no fallback on the same
//! connection, so offering more than one protocol would let a server pick one
//! this module cannot speak.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use crate::fetcher::{FetchError, Method};
use crate::http2::HopResponse;

/// An HTTP/3 client: one QUIC endpoint (its UDP socket), the TLS identity, and
/// the async runtime the request runs on.
///
/// The endpoint is kept for the life of the client, because binding a UDP port
/// per request would waste a socket and lose QUIC's own state.
pub struct Http3Client {
    endpoint: quinn::Endpoint,
    runtime: tokio::runtime::Runtime,
    /// The name resolver, when a DoH endpoint is configured (ADR 0063).
    #[cfg(feature = "ureq")]
    doh: Option<crate::doh::DohResolver>,
}

impl Http3Client {
    /// A client over the platform roots, offering `h3`.
    pub fn new() -> Self {
        Self::build(None).expect("the ring provider supports the default TLS versions")
    }

    /// The same, also trusting `der` (an enterprise root, or a test server).
    /// Trust is added, never relaxed.
    pub fn with_extra_root_der(der: Vec<u8>) -> Result<Self, FetchError> {
        Self::build(Some(der))
    }

    fn build(extra_root: Option<Vec<u8>>) -> Result<Self, FetchError> {
        let tls = build_config(extra_root)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("swiftforge-http3")
            .enable_all()
            .build()
            .map_err(|e| FetchError::Transport(format!("no async runtime: {e}")))?;
        let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
            .map_err(|e| FetchError::Transport(format!("http/3 tls: {e}")))?;
        let mut client_config = quinn::ClientConfig::new(Arc::new(quic));
        // The engine's idleness rule, not QUIC's: a request that stops making
        // progress is closed rather than left to a transport default.
        let mut transport = quinn::TransportConfig::default();
        transport.max_idle_timeout(Some(
            Duration::from_secs(10)
                .try_into()
                .map_err(|_| FetchError::Transport("http/3 idle timeout".into()))?,
        ));
        client_config.transport_config(Arc::new(transport));

        let endpoint = {
            let _guard = runtime.enter();
            let mut endpoint = quinn::Endpoint::client(SocketAddr::from(([127, 0, 0, 1], 0)))
                .map_err(|e| FetchError::Transport(format!("http/3 socket: {e}")))?;
            endpoint.set_default_client_config(client_config);
            endpoint
        };
        Ok(Self {
            endpoint,
            runtime,
            #[cfg(feature = "ureq")]
            doh: None,
        })
    }

    /// The same client, with a name resolver in front of its dials.
    #[cfg(feature = "ureq")]
    pub(crate) fn with_parts(
        extra_root: Option<Vec<u8>>,
        doh: Option<crate::doh::DohResolver>,
    ) -> Result<Self, FetchError> {
        let mut client = Self::build(extra_root)?;
        client.doh = doh;
        Ok(client)
    }

    /// Send one request over HTTP/3.
    ///
    /// `Ok(None)` is a server that did not agree to `h3` in the handshake: the
    /// caller must use another protocol. `Err` is a real failure of a server
    /// this client reached.
    pub fn request(
        &self,
        url: &str,
        method: Method,
        headers: &[(String, String)],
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
        let uri = format!("https://{host}:{port}{target}");
        #[cfg(feature = "ureq")]
        let addr = match &self.doh {
            Some(resolver) => *resolver
                .lookup(&host, port)?
                .first()
                .ok_or_else(|| FetchError::Transport(format!("{host} has no address")))?,
            None => resolve(&host, port)?,
        };
        #[cfg(not(feature = "ureq"))]
        let addr = resolve(&host, port)?;
        let method = method.as_str();
        let endpoint = self.endpoint.clone();

        let work = async move { exchange(endpoint, addr, &host, &uri, method, headers).await };
        let answer = match timeout {
            Some(limit) => self
                .runtime
                .block_on(async { tokio::time::timeout(limit, work).await })
                .map_err(|_| FetchError::Timeout)?,
            None => self.runtime.block_on(work),
        };
        answer
    }
}

impl Default for Http3Client {
    fn default() -> Self {
        Self::new()
    }
}

/// The address to dial. A literal address needs no lookup; a name is resolved
/// once here, because QUIC connects to an address and verifies the name.
fn resolve(host: &str, port: u16) -> Result<SocketAddr, FetchError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    (host, port)
        .to_socket_addrs()
        .map_err(|e| FetchError::Transport(format!("resolve {host}: {e}")))?
        .next()
        .ok_or_else(|| FetchError::Transport(format!("{host} has no address")))
}

/// The root store plus the `h3` ALPN list.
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
    config.alpn_protocols = vec![b"h3".to_vec()];
    // A resumed QUIC session skips the certificate exchange on a later
    // connection, exactly as the HTTP/2 client does.
    config.resumption = rustls::client::Resumption::in_memory_sessions(256);
    Ok(Arc::new(config))
}

fn transport(e: impl std::fmt::Display) -> FetchError {
    FetchError::Transport(format!("http/3: {e}"))
}

/// A handshake the server refused to give `h3` is not a defect of the site: it
/// is an answer, and the caller falls back to HTTP/2.
fn is_no_h3(error: &quinn::ConnectionError) -> bool {
    let text = error.to_string().to_ascii_lowercase();
    text.contains("application protocol") || text.contains("no_application_protocol")
}

/// Connect, ask one question, read the answer to its end.
async fn exchange(
    endpoint: quinn::Endpoint,
    addr: SocketAddr,
    host: &str,
    uri: &str,
    method: &str,
    headers: &[(String, String)],
) -> Result<Option<HopResponse>, FetchError> {
    let connection = match endpoint.connect(addr, host) {
        Ok(connecting) => connecting.await,
        Err(e) => return Err(transport(e)),
    };
    let connection = match connection {
        Ok(connection) => connection,
        Err(e) if is_no_h3(&e) => return Ok(None),
        Err(e) => return Err(transport(e)),
    };

    let (mut driver, mut send_request) = h3::client::new(h3_quinn::Connection::new(connection))
        .await
        .map_err(transport)?;
    // The driver owns the QUIC connection's event loop; without a task polling
    // it, no stream makes progress.
    let driven = tokio::spawn(async move {
        let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });

    let request = build_request(uri, method, headers)?;
    let mut stream = send_request
        .send_request(request)
        .await
        .map_err(transport)?;
    stream.finish().await.map_err(transport)?;
    let response = stream.recv_response().await.map_err(transport)?;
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
    let mut body = Vec::new();
    while let Some(mut chunk) = stream.recv_data().await.map_err(transport)? {
        use bytes::Buf;
        while chunk.has_remaining() {
            let part = chunk.chunk().to_vec();
            body.extend_from_slice(&part);
            chunk.advance(part.len());
        }
    }
    driven.abort();
    Ok(Some(HopResponse {
        status,
        headers,
        body,
    }))
}

fn build_request(
    uri: &str,
    method: &str,
    headers: &[(String, String)],
) -> Result<http::Request<()>, FetchError> {
    let http_method =
        http::Method::from_bytes(method.as_bytes()).map_err(|e| transport(e.to_string()))?;
    let mut builder = http::Request::builder().method(http_method).uri(uri);
    for (name, value) in headers {
        // HTTP/3 derives these from the stream; a caller that sets one must not
        // turn into a protocol error.
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade"
        ) {
            continue;
        }
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.body(()).map_err(|e| transport(e.to_string()))
}
