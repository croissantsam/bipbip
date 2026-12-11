//! The opening handshake: an HTTP/1.1 upgrade, and the checks RFC 6455 puts on
//! its answer.
//!
//! The client sends a random key. The server answers `Sec-WebSocket-Accept`,
//! which is SHA-1 over that key and a fixed GUID, base64-encoded; a wrong value
//! means the answer belongs to another connection, so it is refused rather
//! than read as "close enough". Nothing here relaxes TLS: `wss://` uses the
//! same roots as the HTTP/2 path, plus any root the caller added.

use std::io::Read;
use std::net::Ipv6Addr;
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use super::digest::{base64, sha1};
use crate::fetcher::FetchError;

/// RFC 6455 §1.3: the GUID every accept value is derived from.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// A handshake answer is a few hundred bytes. Anything far larger is not this
/// protocol, and is not buffered without a bound either.
const MAX_HEAD: usize = 16 * 1024;
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
AppleWebKit/537.36 (KHTML, like Gecko) SwiftForge/1.0 Safari/537.36";

/// What a caller may add to the handshake, and nothing the protocol owns.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Sent as `Origin`; a browser sends the document's origin here.
    pub origin: Option<String>,
    /// `Sec-WebSocket-Protocol` names, in preference order.
    pub subprotocols: Vec<String>,
    /// Extra request headers (a cookie, an authorization token). A name the
    /// handshake owns is refused instead of quietly replaced.
    pub headers: Vec<(String, String)>,
    /// Covers the dial and the handshake, not the socket that follows.
    pub timeout: Option<Duration>,
}

/// Where the socket goes, and the request line it needs.
#[derive(Debug, Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    /// Path and query, as the request line wants them.
    pub target: String,
    /// The `Host` value: the port only when it is not the scheme's default.
    pub authority: String,
}

impl Target {
    pub fn parse(url: &str) -> Result<Target, FetchError> {
        let parsed = Url::parse(url).map_err(|e| FetchError::BadUrl(e.to_string()))?;
        let secure = match parsed.scheme() {
            "ws" => false,
            "wss" => true,
            other => return Err(FetchError::UnsupportedScheme(other.to_string())),
        };
        let host = parsed
            .host_str()
            .ok_or_else(|| FetchError::BadUrl(format!("{url} has no host")))?
            .to_string();
        let default_port = if secure { 443 } else { 80 };
        let port = parsed.port_or_known_default().unwrap_or(default_port);
        let target = match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_string(),
        };
        let target = if target.is_empty() {
            "/".to_string()
        } else {
            target
        };
        let shown = if host.parse::<Ipv6Addr>().is_ok() {
            format!("[{host}]")
        } else {
            host.clone()
        };
        let authority = if port == default_port {
            shown
        } else {
            format!("{shown}:{port}")
        };
        Ok(Target {
            host,
            port,
            secure,
            target,
            authority,
        })
    }
}

/// The `Sec-WebSocket-Accept` value RFC 6455 derives from `key`.
pub fn accept_for(key: &str) -> String {
    let mut joined = Vec::with_capacity(key.len() + GUID.len());
    joined.extend_from_slice(key.as_bytes());
    joined.extend_from_slice(GUID.as_bytes());
    base64(&sha1(&joined))
}

/// The request head: the upgrade, the key, and whatever the caller added.
pub fn request_head(
    target: &Target,
    key: &str,
    options: &Options,
) -> Result<String, FetchError> {
    let mut head = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {USER_AGENT}\r\n",
        target.target, target.authority
    );
    if let Some(origin) = &options.origin {
        head.push_str(&format!("Origin: {origin}\r\n"));
    }
    if !options.subprotocols.is_empty() {
        head.push_str(&format!(
            "Sec-WebSocket-Protocol: {}\r\n",
            options.subprotocols.join(", ")
        ));
    }
    for (name, value) in &options.headers {
        if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            return Err(FetchError::Transport(format!(
                "a header carries a line break: {name}"
            )));
        }
        let lower = name.to_ascii_lowercase();
        if lower == "host"
            || lower == "upgrade"
            || lower == "connection"
            || lower.starts_with("sec-websocket-")
        {
            return Err(FetchError::Transport(format!(
                "the handshake owns the `{name}` header"
            )));
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    Ok(head)
}

/// Read the answer head, up to and including its blank line.
pub fn read_head(stream: &mut impl Read) -> Result<String, FetchError> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte).map_err(super::io_error)? == 0 {
            return Err(FetchError::Transport(
                "the server closed before answering the handshake".into(),
            ));
        }
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
        if head.len() > MAX_HEAD {
            return Err(FetchError::Transport(
                "the handshake answer is larger than this client accepts".into(),
            ));
        }
    }
    String::from_utf8(head)
        .map_err(|_| FetchError::Transport("the handshake answer is not UTF-8".into()))
}

/// Check the answer against the key this client sent, and against the
/// subprotocols it offered. Answers the selected subprotocol, if any.
pub fn check_answer(
    answer: &str,
    key: &str,
    offered: &[String],
) -> Result<Option<String>, FetchError> {
    let mut lines = answer.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    if !status_line.starts_with("HTTP/1.1") || status_line.split(' ').nth(1) != Some("101") {
        return Err(FetchError::Transport(format!(
            "the server answered `{status_line}` instead of 101 Switching Protocols"
        )));
    }

    let mut upgrade = None;
    let mut connection = None;
    let mut accept = None;
    let mut chosen = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "upgrade" => upgrade = Some(value.to_string()),
            "connection" => connection = Some(value.to_string()),
            "sec-websocket-accept" => accept = Some(value.to_string()),
            "sec-websocket-protocol" => chosen = Some(value.to_string()),
            // None was offered, so any choice is a server answering a
            // handshake this client did not send.
            "sec-websocket-extensions" if !value.is_empty() => {
                return Err(FetchError::Transport(format!(
                    "the server selected an extension that was not offered: {value}"
                )))
            }
            _ => {}
        }
    }

    let upgrade = upgrade
        .ok_or_else(|| FetchError::Transport("the answer has no `Upgrade` header".into()))?;
    if !upgrade
        .split(',')
        .any(|token| token.trim().eq_ignore_ascii_case("websocket"))
    {
        return Err(FetchError::Transport(format!(
            "the answer does not upgrade to websocket: {upgrade}"
        )));
    }
    let connection = connection
        .ok_or_else(|| FetchError::Transport("the answer has no `Connection` header".into()))?;
    if !connection
        .split(',')
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    {
        return Err(FetchError::Transport(format!(
            "the answer does not say `Upgrade`: {connection}"
        )));
    }
    let accept = accept.ok_or_else(|| {
        FetchError::Transport("the answer has no `Sec-WebSocket-Accept` header".into())
    })?;
    if accept != accept_for(key) {
        return Err(FetchError::Transport(
            "the server answered the wrong Sec-WebSocket-Accept".into(),
        ));
    }

    match chosen {
        Some(name) if !offered.iter().any(|one| one.eq_ignore_ascii_case(name.trim())) => {
            Err(FetchError::Transport(format!(
                "the server selected a subprotocol that was not offered: {name}"
            )))
        }
        Some(name) => Ok(Some(name.trim().to_string())),
        None => Ok(None),
    }
}

/// The client half of the TLS identity, over the platform roots.
pub fn tls_config(extra_root: Option<Vec<u8>>) -> Result<Arc<rustls::ClientConfig>, FetchError> {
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
    // A WebSocket over TLS is an HTTP/1.1 upgrade, not an HTTP/2 stream.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example RFC 6455 §1.3 gives, so the GUID and the digest are pinned
    /// to the standard rather than to this client's own output.
    #[test]
    fn the_rfc_6455_example_key_answers_its_example_accept() {
        assert_eq!(
            accept_for("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn a_request_names_the_path_and_the_authority() {
        let target = Target::parse("ws://example.test:8080/chat?room=1").expect("a socket URL");
        assert_eq!(target.target, "/chat?room=1");
        assert_eq!(target.authority, "example.test:8080");
        let head = request_head(&target, "a2V5", &Options::default()).expect("a head");
        assert!(head.starts_with("GET /chat?room=1 HTTP/1.1\r\n"));
        assert!(head.contains("Host: example.test:8080\r\n"));
        assert!(head.contains("Sec-WebSocket-Version: 13\r\n"));
    }
}
