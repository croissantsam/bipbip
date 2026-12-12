//! The wire form of one HTTP/2 hop: its URI, the TLS setup that offers `h2`,
//! and the header block the request is built from.
//!
//! Nothing here opens a socket or reads a frame; [`crate::Http2Client`] does
//! that. These pieces are apart because they are pure: the same URL always
//! yields the same hop, and the same headers always yield the same head.

use std::sync::Arc;

use crate::fetcher::FetchError;

/// The parts of one hop this transport answers.
pub(crate) struct Hop {
    pub host: String,
    pub port: u16,
    pub authority: String,
    pub uri: String,
}

/// Split `url` into the pieces a hop needs, or `None` when it is not `https`:
/// only an encrypted connection offers ALPN.
pub(crate) fn hop_target(url: &str) -> Result<Option<Hop>, FetchError> {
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
    Ok(Some(Hop {
        uri: format!("https://{authority}{target}"),
        host,
        port,
        authority,
    }))
}

/// The root store plus the ALPN list. `h2` is offered first: a server that
/// supports both should speak the newer protocol.
pub(crate) fn build_config(
    extra_root: Option<Vec<u8>>,
) -> Result<Arc<rustls::ClientConfig>, FetchError> {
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

/// One error shape for this transport.
pub(crate) fn transport(e: impl std::fmt::Display) -> FetchError {
    FetchError::Transport(format!("http/2: {e}"))
}

/// The request head both paths send. Hop-by-hop headers are forbidden in
/// HTTP/2 and belong to the HTTP/1.1 transport; the engine never sets one, but
/// a caller that does must not turn into a protocol error.
pub(crate) fn build_request(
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

/// The status and header list of a response head, in the form the engine reads.
pub(crate) fn head_parts(response: &http::Response<h2::RecvStream>) -> (u16, Vec<(String, String)>) {
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    (response.status().as_u16(), headers)
}
