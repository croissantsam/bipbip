//! Origin and site identity (phase 1 of ADR 0010).
//!
//! A browser's security decisions are all phrased in terms of "which origin is
//! this?" and "are these the same site?". This crate is the single place that
//! answers those questions so the rest of the engine never re-implements URL
//! comparison by string prefix — the classic way to introduce an origin bug.
//!
//! Scope for phase 1 (see `docs/decisions/0010-process-isolation-and-origin-model.md`):
//!
//! - `Origin` is `scheme://host[:port]` for network schemes, and *opaque* for
//!   everything else (`file:`, `data:`, `blob:`, `javascript:`, unknown schemes,
//!   and any URL we cannot normalize safely).
//! - `Site` is a conservative approximation of "registrable domain": the scheme
//!   plus the exact host, with no public-suffix list yet. That over-isolates
//!   (`a.example.com` and `b.example.com` are different sites), which is the
//!   safe direction; the PSL is a tracked dependency for a later phase.
//! - No policy is applied here. This crate only *identifies* origins; whether a
//!   cross-origin access is allowed belongs to the layer enforcing it.

use std::sync::atomic::{AtomicU64, Ordering};

use url::Url;

/// Errors from parsing an origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginError {
    /// The input is not an absolute URL with a scheme.
    InvalidUrl(String),
    /// The URL is absolute but has no usable host (e.g. `http:///x`).
    MissingHost,
}

impl std::fmt::Display for OriginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OriginError::InvalidUrl(s) => write!(f, "invalid url: {s}"),
            OriginError::MissingHost => write!(f, "url has no host"),
        }
    }
}

impl std::error::Error for OriginError {}

/// A URL scheme, normalized to lowercase.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scheme {
    Http,
    Https,
    Ws,
    Wss,
    /// Any other scheme. Network schemes beyond the four above are opaque for
    /// origin purposes in phase 1.
    Other(String),
}

impl Scheme {
    /// Normalize a scheme string (case-insensitive).
    pub fn parse(s: &str) -> Scheme {
        match s.to_ascii_lowercase().as_str() {
            "http" => Scheme::Http,
            "https" => Scheme::Https,
            "ws" => Scheme::Ws,
            "wss" => Scheme::Wss,
            other => Scheme::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
            Scheme::Ws => "ws",
            Scheme::Wss => "wss",
            Scheme::Other(s) => s,
        }
    }

    /// The default port for this scheme, if it has one.
    pub fn default_port(&self) -> Option<u16> {
        match self {
            Scheme::Http | Scheme::Ws => Some(80),
            Scheme::Https | Scheme::Wss => Some(443),
            Scheme::Other(_) => None,
        }
    }

    /// Whether this scheme is a secure context / TLS scheme.
    pub fn is_secure(&self) -> bool {
        matches!(self, Scheme::Https | Scheme::Wss)
    }

    /// Whether origins on this scheme are tuple origins (vs. opaque).
    pub fn is_network(&self) -> bool {
        self.default_port().is_some()
    }
}

/// A serialized origin: `scheme://host[:port]`, or `"null"` for opaque origins.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A `scheme://host:port` tuple origin.
    Tuple {
        scheme: Scheme,
        /// Lowercase, punycoded (the `url` crate does both), no trailing dot.
        host: String,
        /// Effective port; default ports are stored normalized (80/443/…).
        port: u16,
    },
    /// An opaque origin: never same-origin with anything, including itself.
    /// The nonce distinguishes separately-created opaque origins so they can be
    /// used as map keys without colliding.
    Opaque { scheme: String, nonce: u64 },
}

static OPAQUE_NONCE: AtomicU64 = AtomicU64::new(1);

impl Origin {
    /// Build a fresh opaque origin for `scheme`.
    pub fn opaque(scheme: &str) -> Origin {
        Origin::Opaque {
            scheme: scheme.to_ascii_lowercase(),
            nonce: OPAQUE_NONCE.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Parse an absolute URL into an origin.
    ///
    /// Unsupported schemes and URLs without a usable host produce an opaque
    /// origin (that is the spec's answer for `file:`, `data:`, `blob:`, …), not
    /// an error. Only strings that are not URLs at all are errors.
    pub fn parse(url: &str) -> Result<Origin, OriginError> {
        let parsed = Url::parse(url).map_err(|e| OriginError::InvalidUrl(e.to_string()))?;
        Ok(Origin::from_url(&parsed))
    }

    /// Origin of a page URL, degrading to an opaque origin on parse failure.
    /// Convenience for callers that must not fail (e.g. a navigation URL that
    /// came from a redirect).
    pub fn from_page_url(url: &str) -> Origin {
        Origin::parse(url).unwrap_or_else(|_| Origin::opaque("invalid"))
    }

    /// Origin of a parsed URL.
    pub fn from_url(url: &Url) -> Origin {
        let scheme = Scheme::parse(url.scheme());
        if !scheme.is_network() {
            return Origin::opaque(scheme.as_str());
        }
        let Some(host) = normalize_host(url.host_str().unwrap_or("")) else {
            return Origin::opaque(scheme.as_str());
        };
        let port = match url.port_or_known_default() {
            Some(p) => p,
            None => return Origin::opaque(scheme.as_str()),
        };
        Origin::Tuple { scheme, host, port }
    }

    /// Whether this is an opaque origin.
    pub fn is_opaque(&self) -> bool {
        matches!(self, Origin::Opaque { .. })
    }

    /// The tuple parts, if this is a tuple origin.
    pub fn tuple(&self) -> Option<(&Scheme, &str, u16)> {
        match self {
            Origin::Tuple { scheme, host, port } => Some((scheme, host, *port)),
            Origin::Opaque { .. } => None,
        }
    }

    /// Canonical serialization. Default ports are omitted.
    pub fn serialize(&self) -> String {
        match self {
            Origin::Tuple { scheme, host, port } => {
                if Some(*port) == scheme.default_port() {
                    format!("{}://{}", scheme.as_str(), host)
                } else {
                    format!("{}://{}:{}", scheme.as_str(), host, port)
                }
            }
            Origin::Opaque { .. } => "null".to_string(),
        }
    }

    /// Value for the `Origin` request header (`"null"` for opaque origins).
    pub fn header_value(&self) -> String {
        self.serialize()
    }

    /// Stable identity key for per-origin storage.
    ///
    /// Tuple origins use their serialization, so documents of one origin share
    /// a key. Opaque origins include their nonce, so each opaque origin gets its
    /// own key and nothing is shared with another opaque origin (or with itself
    /// after a navigation).
    pub fn key(&self) -> String {
        match self {
            Origin::Tuple { .. } => self.serialize(),
            Origin::Opaque { scheme, nonce } => format!("opaque:{scheme}:{nonce}"),
        }
    }

    /// The site this origin belongs to, if it is a tuple origin.
    ///
    /// Phase 1 is conservative: the site is scheme + exact host (no port, no
    /// public-suffix reduction), so subdomains are *different* sites. That
    /// over-isolates rather than under-isolates.
    pub fn site(&self) -> Option<Site> {
        match self {
            Origin::Tuple { scheme, host, .. } => Some(Site {
                scheme: scheme.clone(),
                host: host.clone(),
            }),
            Origin::Opaque { .. } => None,
        }
    }

    /// Whether two origins are the same origin (opaque origins never are).
    pub fn is_same_origin(&self, other: &Origin) -> bool {
        match (self.tuple(), other.tuple()) {
            (Some((s1, h1, p1)), Some((s2, h2, p2))) => s1 == s2 && h1 == h2 && p1 == p2,
            _ => false,
        }
    }

    /// Whether two origins are in the same site (conservative phase-1 rule).
    pub fn is_same_site(&self, other: &Origin) -> bool {
        match (self.site(), other.site()) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.serialize())
    }
}

/// A site: the isolation key used by cookies, storage partitioning, and the
/// future renderer-per-site process model.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Site {
    pub scheme: Scheme,
    pub host: String,
}

impl Site {
    /// Site of an origin, if it has one.
    pub fn from_origin(origin: &Origin) -> Option<Site> {
        origin.site()
    }

    /// Site of a URL.
    pub fn from_url(url: &Url) -> Option<Site> {
        Origin::from_url(url).site()
    }

    /// Site of a URL string, if it parses and is a tuple origin.
    pub fn from_url_str(url: &str) -> Option<Site> {
        Url::parse(url).ok().and_then(|u| Site::from_url(&u))
    }

    /// Canonical serialization: `scheme://host` (no port — a site spans ports).
    pub fn serialize(&self) -> String {
        format!("{}://{}", self.scheme.as_str(), self.host)
    }
}

impl std::fmt::Display for Site {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.serialize())
    }
}

/// Normalize a host for origin comparison: lowercase, strip a trailing dot, and
/// reject anything that could be used to confuse a comparison (whitespace,
/// control characters, delimiters that should have been parsed as a userinfo,
/// path, or port separator). IPv6 literals are bracketed and validated instead
/// of being rejected for their colons.
fn normalize_host(raw: &str) -> Option<String> {
    let host = raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        let valid = !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
        return if valid { Some(host) } else { None };
    }
    if host
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '@' | '/' | '\\' | '#' | '?' | ':'))
    {
        return None;
    }
    Some(host)
}

/// The site string for a request URL, used as the cookie/storage partition key.
/// Returns `None` for opaque URLs (no partitioning, no persistence).
pub fn partition_key_for(url: &str) -> Option<String> {
    Site::from_url_str(url).map(|s| s.serialize())
}

/// Referrer to send for a request, per a phase-1 subset of
/// `strict-origin-when-cross-origin`: the full URL for same-origin requests,
/// only the origin for cross-origin ones, and nothing at all when the
/// initiator is opaque (local files, `data:` URLs).
pub fn referrer_for(initiator_url: &str, target_url: &str) -> Option<String> {
    if initiator_url.is_empty() {
        return None;
    }
    let initiator = Origin::parse(initiator_url).ok()?;
    if initiator.is_opaque() {
        return None;
    }
    let target = Origin::parse(target_url).ok()?;
    if initiator.is_same_origin(&target) {
        Some(initiator_url.to_string())
    } else {
        Some(initiator.serialize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(url: &str) -> String {
        Origin::parse(url).unwrap().serialize()
    }

    #[test]
    fn normalizes_tuple_origins() {
        assert_eq!(origin("https://example.com/path?q=1#f"), "https://example.com");
        assert_eq!(origin("https://example.com:443/"), "https://example.com");
        assert_eq!(origin("http://example.com:80/"), "http://example.com");
        assert_eq!(origin("http://example.com:8080/"), "http://example.com:8080");
        assert_eq!(origin("https://EXAMPLE.COM/"), "https://example.com");
        assert_eq!(origin("https://example.com./"), "https://example.com");
        assert_eq!(
            origin("https://user:secret@example.com/x"),
            "https://example.com"
        );
        // Non-ASCII hosts are punycoded by the URL parser.
        assert_eq!(origin("https://bücher.example/"), "https://xn--bcher-kva.example");
        assert_eq!(origin("wss://socket.example/signal"), "wss://socket.example");
        // IPv6 literals keep their brackets and are not treated as opaque.
        assert_eq!(origin("https://[::1]:8443/x"), "https://[::1]:8443");
        assert_eq!(origin("http://[2001:db8::1]/"), "http://[2001:db8::1]");
    }

    #[test]
    fn userinfo_cannot_spoof_host() {
        // The parsed host is `evil.com`, never `example.com`.
        assert_eq!(origin("https://example.com@evil.com/"), "https://evil.com");
        assert_eq!(origin("https://example.com.evil.com/"), "https://example.com.evil.com");
    }

    #[test]
    fn non_network_schemes_are_opaque() {
        for url in [
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/1234",
            "javascript:alert(1)",
            "about:blank",
        ] {
            let o = Origin::parse(url).unwrap();
            assert!(o.is_opaque(), "{url} should be opaque");
            assert_eq!(o.serialize(), "null");
            assert_eq!(o.header_value(), "null");
        }
    }

    #[test]
    fn bad_input_is_an_error_not_an_origin() {
        assert!(matches!(
            Origin::parse("not a url"),
            Err(OriginError::InvalidUrl(_))
        ));
        // An absolute scheme with no host is unparseable as a URL.
        assert!(Origin::parse("https:").is_err());
        assert!(Origin::from_page_url("https:").is_opaque());
    }

    #[test]
    fn same_origin_rules() {
        let a = Origin::parse("https://example.com/a").unwrap();
        let also_a = Origin::parse("https://EXAMPLE.com.:443/b").unwrap();
        let port = Origin::parse("https://example.com:8443/").unwrap();
        let http = Origin::parse("http://example.com/").unwrap();
        let sub = Origin::parse("https://sub.example.com/").unwrap();

        assert!(a.is_same_origin(&also_a));
        assert!(!a.is_same_origin(&port));
        assert!(!a.is_same_origin(&http));
        assert!(!a.is_same_origin(&sub));
    }

    #[test]
    fn opaque_origins_are_never_same_origin() {
        let file = Origin::parse("file:///a").unwrap();
        let other_file = Origin::parse("file:///a").unwrap();
        assert!(!file.is_same_origin(&file));
        assert!(!file.is_same_origin(&other_file));
        // Distinct opaque origins are distinct map keys.
        assert_ne!(file, other_file);
    }

    #[test]
    fn same_site_is_conservative() {
        let a = Origin::parse("https://a.example.com/").unwrap();
        let b = Origin::parse("https://b.example.com/").unwrap();
        let port = Origin::parse("https://a.example.com:8443/").unwrap();
        let http = Origin::parse("http://a.example.com/").unwrap();

        // Same scheme + host, different port: same site, different origin.
        assert!(a.is_same_site(&port));
        assert!(!a.is_same_origin(&port));
        // Subdomains are NOT the same site until the PSL lands (over-isolation).
        assert!(!a.is_same_site(&b));
        // A scheme downgrade is never the same site.
        assert!(!a.is_same_site(&http));
    }

    #[test]
    fn site_serialization_and_parse() {
        let s = Site::from_url_str("https://Example.com.:8443/x").unwrap();
        assert_eq!(s.serialize(), "https://example.com");
        assert_eq!(Site::from_url_str("file:///x"), None);
        assert_eq!(Site::from_url_str("data:text/plain,x"), None);
    }

    #[test]
    fn referrer_trims_to_origin_cross_site() {
        assert_eq!(
            referrer_for("https://a.example/page?x=1", "https://a.example/api").as_deref(),
            Some("https://a.example/page?x=1")
        );
        assert_eq!(
            referrer_for("https://a.example/page", "https://b.example/api").as_deref(),
            Some("https://a.example")
        );
        assert_eq!(referrer_for("file:///tmp/a.html", "https://a.example/"), None);
        assert_eq!(referrer_for("", "https://a.example/"), None);
    }

    #[test]
    fn partition_key_ignores_port_and_path() {
        assert_eq!(
            partition_key_for("https://example.com:8443/a/b").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(partition_key_for("about:blank"), None);
    }
}
