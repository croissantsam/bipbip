//! Cookies with attributes and partitioning (phase 1 of ADR 0010).
//!
//! Scope: `Secure`, `HttpOnly`, `SameSite`, `Domain`/host-only, `Path`,
//! `Max-Age` (and expiry by absolute time), partitioned cookies (top-level site
//! key), plus the lookups a renderer needs: the network `Cookie` header and the
//! `document.cookie` view (which must never include `HttpOnly` cookies).
//!
//! Deliberately not implemented in this phase: `Expires` date parsing (such
//! cookies are treated as session cookies), the public-suffix list (domain
//! cookies must be at least two labels, which rejects `Domain=com`), and
//! eviction policy for size limits (documented as a gap, phase 5).

use swiftforge_origin::Site;
use url::Url;

/// `SameSite` attribute. `Lax` is the default for cookies that do not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

impl SameSite {
    fn parse(value: &str) -> Option<SameSite> {
        match value.trim().to_ascii_lowercase().as_str() {
            "strict" => Some(SameSite::Strict),
            "lax" => Some(SameSite::Lax),
            "none" => Some(SameSite::None),
            _ => None,
        }
    }
}

/// A stored cookie.
#[derive(Debug, Clone)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Cookie domain (lowercase, no leading dot).
    pub domain: String,
    /// True when no `Domain` attribute was set: the cookie only matches `domain`
    /// exactly, never its subdomains.
    pub host_only: bool,
    pub path: String,
    /// Expiry as seconds since the Unix epoch, if persistent.
    pub expires: Option<i64>,
    /// Only sent over secure schemes.
    pub secure: bool,
    /// Hidden from `document.cookie` (sent on requests only).
    pub http_only: bool,
    pub same_site: SameSite,
    /// Top-level site this cookie is partitioned to, if partitioned.
    pub partition: Option<String>,
}

/// Why a `Set-Cookie` was rejected. Rejection is silent on the wire, as in
/// browsers; the variants exist so tests and diagnostics can tell the cases
/// apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieError {
    /// The header or the request URL could not be parsed.
    Malformed,
    /// The request URL is not a network URL.
    UnsupportedScheme,
    /// `Secure` over a non-secure scheme.
    SecureOverInsecure,
    /// `SameSite=None` requires `Secure`.
    SameSiteNoneWithoutSecure,
    /// A partitioned cookie must be `Secure`.
    PartitionedWithoutSecure,
    /// A `Partitioned` cookie arrived without a top-level site to key it to.
    PartitionedWithoutTopLevelSite,
    /// `Domain` does not domain-match the request host, or is a bare TLD.
    InvalidDomain,
}

impl std::fmt::Display for CookieError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            CookieError::Malformed => "malformed cookie header",
            CookieError::UnsupportedScheme => "cookie over unsupported scheme",
            CookieError::SecureOverInsecure => "secure cookie over insecure scheme",
            CookieError::SameSiteNoneWithoutSecure => "SameSite=None without Secure",
            CookieError::PartitionedWithoutSecure => "partitioned cookie without Secure",
            CookieError::PartitionedWithoutTopLevelSite => {
                "partitioned cookie without a top-level site"
            }
            CookieError::InvalidDomain => "invalid cookie domain",
        };
        f.write_str(s)
    }
}

impl std::error::Error for CookieError {}

/// An in-memory cookie store. All lookups take the partition (top-level site)
/// explicitly so a renderer can never reach another site's cookies.
#[derive(Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn new() -> Self {
        CookieJar::default()
    }

    /// Parse a `Set-Cookie` header value and store (or delete) the cookie.
    ///
    /// `partition` is the top-level site the response was loaded under; pass
    /// `None` when there is none. It only keys cookies that carry the
    /// `Partitioned` attribute — everything else is stored unpartitioned.
    /// `now` is seconds since the Unix epoch.
    pub fn store(
        &mut self,
        header: &str,
        request_url: &str,
        partition: Option<&Site>,
        now: i64,
    ) -> Result<(), CookieError> {
        let url = Url::parse(request_url).map_err(|_| CookieError::Malformed)?;
        let scheme = swiftforge_origin::Scheme::parse(url.scheme());
        if !scheme.is_network() {
            return Err(CookieError::UnsupportedScheme);
        }
        let host = url
            .host_str()
            .ok_or(CookieError::Malformed)?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if host.is_empty() {
            return Err(CookieError::Malformed);
        }
        let secure_channel = scheme.is_secure();

        let mut parts = header.split(';').map(str::trim);
        let pair = parts.next().ok_or(CookieError::Malformed)?;
        let (name, value) = pair.split_once('=').ok_or(CookieError::Malformed)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(CookieError::Malformed);
        }

        let mut domain_attr: Option<String> = None;
        let mut path_attr: Option<String> = None;
        let mut secure = false;
        let mut http_only = false;
        let mut same_site = SameSite::Lax;
        let mut expires: Option<i64> = None;
        let mut delete = false;
        let mut partitioned = false;

        for attr in parts {
            if attr.is_empty() {
                continue;
            }
            let (key, val) = match attr.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim().to_string()),
                None => (attr.trim().to_ascii_lowercase(), String::new()),
            };
            match key.as_str() {
                "secure" => secure = true,
                "partitioned" => partitioned = true,
                "httponly" => http_only = true,
                "samesite" => {
                    // Unknown values fall back to the default (Lax).
                    if let Some(s) = SameSite::parse(&val) {
                        same_site = s;
                    }
                }
                "domain" => {
                    let d = val.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase();
                    if d.is_empty() {
                        continue;
                    }
                    domain_attr = Some(d);
                }
                "path" => {
                    if val.starts_with('/') {
                        path_attr = Some(val);
                    }
                }
                "max-age" => {
                    if let Ok(secs) = val.parse::<i64>() {
                        if secs <= 0 {
                            delete = true;
                        } else {
                            expires = Some(now.saturating_add(secs));
                        }
                    }
                }
                // `Expires` date parsing is out of scope for phase 1: the cookie
                // stays a session cookie (documented above).
                _ => {}
            }
        }

        let (domain, host_only) = match domain_attr {
            Some(d) => {
                // Conservative public-suffix guard: require at least two labels
                // so `Domain=com` cannot be set.
                if !d.contains('.') || !domain_matches(&d, &host) {
                    return Err(CookieError::InvalidDomain);
                }
                (d, false)
            }
            None => (host.clone(), true),
        };

        if secure && !secure_channel {
            return Err(CookieError::SecureOverInsecure);
        }
        if same_site == SameSite::None && !secure {
            return Err(CookieError::SameSiteNoneWithoutSecure);
        }
        if partitioned && !secure {
            return Err(CookieError::PartitionedWithoutSecure);
        }

        let path = path_attr.unwrap_or_else(|| default_path(url.path()));
        // `partition` is the top-level site of the load, not a claim about this
        // cookie: only cookies that opt in with `Partitioned` are keyed to it.
        let partition_key = if partitioned {
            Some(
                partition
                    .ok_or(CookieError::PartitionedWithoutTopLevelSite)?
                    .serialize(),
            )
        } else {
            None
        };

        self.cookies.retain(|c| {
            !(c.name == name
                && c.domain == domain
                && c.path == path
                && c.partition == partition_key)
        });
        if delete {
            return Ok(());
        }

        self.cookies.push(Cookie {
            name: name.to_string(),
            value: value.trim().to_string(),
            domain,
            host_only,
            path,
            expires,
            secure,
            http_only,
            same_site,
            partition: partition_key,
        });
        Ok(())
    }

    /// The `Cookie` request header for `url`, including `HttpOnly` cookies.
    /// `partition` must be the top-level site of the load.
    pub fn request_header(
        &self,
        url: &str,
        partition: Option<&Site>,
        now: i64,
    ) -> Option<String> {
        let partition_key = partition.map(|p| p.serialize());
        let candidates = self.matching(url, partition_key.as_deref(), now)?;
        Some(join(&candidates))
    }

    /// The `document.cookie` view for `url`: never includes `HttpOnly` cookies.
    pub fn script_header(
        &self,
        url: &str,
        partition: Option<&Site>,
        now: i64,
    ) -> Option<String> {
        let partition_key = partition.map(|p| p.serialize());
        let candidates: Vec<&Cookie> = self
            .matching(url, partition_key.as_deref(), now)?
            .into_iter()
            .filter(|c| !c.http_only)
            .collect();
        if candidates.is_empty() {
            None
        } else {
            Some(join(&candidates))
        }
    }

    /// Every stored cookie, for diagnostics and tests.
    pub fn cookies(&self) -> &[Cookie] {
        &self.cookies
    }

    /// Drop expired cookies; returns how many were removed.
    pub fn remove_expired(&mut self, now: i64) -> usize {
        let before = self.cookies.len();
        self.cookies
            .retain(|c| c.expires.map(|e| e > now).unwrap_or(true));
        before - self.cookies.len()
    }

    /// Remove every cookie partitioned to `site` (used when a site's storage is
    /// cleared). Returns how many were removed.
    pub fn clear_partition(&mut self, site: &Site) -> usize {
        let key = site.serialize();
        let before = self.cookies.len();
        self.cookies
            .retain(|c| c.partition.as_deref() != Some(key.as_str()));
        before - self.cookies.len()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    fn matching(&self, url: &str, partition: Option<&str>, now: i64) -> Option<Vec<&Cookie>> {
        let url = Url::parse(url).ok()?;
        let scheme = swiftforge_origin::Scheme::parse(url.scheme());
        if !scheme.is_network() {
            return None;
        }
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        let path = url.path();
        let secure_channel = scheme.is_secure();
        let matches: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| !c.expires.map(|e| e <= now).unwrap_or(false))
            .filter(|c| host_matches(c, &host))
            .filter(|c| path_matches(&c.path, path))
            .filter(|c| !c.secure || secure_channel)
            // Unpartitioned cookies are visible everywhere; partitioned ones
            // only under their own top-level site.
            .filter(|c| match &c.partition {
                None => true,
                Some(p) => Some(p.as_str()) == partition,
            })
            .collect();
        if matches.is_empty() {
            None
        } else {
            Some(matches)
        }
    }

    // ---- Compatibility wrappers (pre-ADR call sites) ----

    /// Store without attributes/partition checks beyond the defaults.
    pub fn set_from_header(&mut self, header: &str, request_url: &str) {
        let _ = self.store(header, request_url, None, 0);
    }

    /// Unpartitioned request header at time 0.
    pub fn header_for(&self, url: &str) -> Option<String> {
        self.request_header(url, None, 0)
    }
}

fn join(cookies: &[&Cookie]) -> String {
    cookies
        .iter()
        .map(|c| format!("{}={}", c.name, c.value))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Host-only cookies match exactly; domain cookies also match subdomains.
fn host_matches(cookie: &Cookie, host: &str) -> bool {
    if cookie.host_only {
        host == cookie.domain
    } else {
        domain_matches(&cookie.domain, host)
    }
}

/// Domain-match per RFC 6265: exact, or a subdomain of the cookie domain.
fn domain_matches(cookie_domain: &str, host: &str) -> bool {
    host == cookie_domain || host.ends_with(&format!(".{cookie_domain}"))
}

/// Path-match per RFC 6265.
fn path_matches(cookie_path: &str, req_path: &str) -> bool {
    if req_path == cookie_path {
        return true;
    }
    if !req_path.starts_with(cookie_path) {
        return false;
    }
    cookie_path.ends_with('/') || req_path[cookie_path.len()..].starts_with('/')
}

/// Default cookie path: the directory of the request path, per RFC 6265.
fn default_path(req_path: &str) -> String {
    if !req_path.starts_with('/') {
        return "/".to_string();
    }
    match req_path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => req_path[..i].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str) -> Site {
        Site::from_url_str(url).unwrap()
    }

    #[test]
    fn secure_cookies_are_https_only() {
        let mut jar = CookieJar::new();
        assert_eq!(
            jar.store("a=1; Secure", "http://example.com/", None, 0),
            Err(CookieError::SecureOverInsecure)
        );
        jar.store("a=1; Secure", "https://example.com/", None, 0)
            .unwrap();
        assert!(jar
            .request_header("http://example.com/", None, 0)
            .is_none());
        assert_eq!(
            jar.request_header("https://example.com/", None, 0).as_deref(),
            Some("a=1")
        );
    }

    #[test]
    fn http_only_is_hidden_from_scripts_only() {
        let mut jar = CookieJar::new();
        jar.store("sid=1; HttpOnly; Secure", "https://example.com/", None, 0)
            .unwrap();
        jar.store("theme=dark", "https://example.com/", None, 0)
            .unwrap();
        assert_eq!(
            jar.request_header("https://example.com/", None, 0).as_deref(),
            Some("sid=1; theme=dark")
        );
        assert_eq!(
            jar.script_header("https://example.com/", None, 0).as_deref(),
            Some("theme=dark")
        );
    }

    #[test]
    fn host_only_does_not_leak_to_subdomains() {
        let mut jar = CookieJar::new();
        jar.store("a=1", "https://example.com/", None, 0).unwrap();
        assert!(jar
            .request_header("https://sub.example.com/", None, 0)
            .is_none());
    }

    #[test]
    fn domain_cookie_reaches_subdomains_only_after_matching() {
        let mut jar = CookieJar::new();
        jar.store("a=1; Domain=.example.com", "https://www.example.com/", None, 0)
            .unwrap();
        assert!(jar
            .request_header("https://api.example.com/", None, 0)
            .is_some());
        assert!(jar.request_header("https://example.com/", None, 0).is_some());
        assert!(jar
            .request_header("https://notexample.com/", None, 0)
            .is_none());
    }

    #[test]
    fn bare_tld_and_foreign_domains_are_rejected() {
        let mut jar = CookieJar::new();
        assert_eq!(
            jar.store("a=1; Domain=com", "https://example.com/", None, 0),
            Err(CookieError::InvalidDomain)
        );
        assert_eq!(
            jar.store("a=1; Domain=evil.com", "https://example.com/", None, 0),
            Err(CookieError::InvalidDomain)
        );
        assert!(jar.is_empty());
    }

    #[test]
    fn samesite_none_requires_secure() {
        let mut jar = CookieJar::new();
        assert_eq!(
            jar.store("a=1; SameSite=None", "https://example.com/", None, 0),
            Err(CookieError::SameSiteNoneWithoutSecure)
        );
        jar.store(
            "a=1; SameSite=None; Secure",
            "https://example.com/",
            None,
            0,
        )
        .unwrap();
        assert_eq!(jar.cookies()[0].same_site, SameSite::None);
    }

    #[test]
    fn max_age_zero_deletes_and_expiry_is_honoured() {
        let mut jar = CookieJar::new();
        jar.store("a=1; Max-Age=60", "https://example.com/", None, 1_000)
            .unwrap();
        assert!(jar
            .request_header("https://example.com/", None, 1_059)
            .is_some());
        assert!(jar
            .request_header("https://example.com/", None, 1_060)
            .is_none());
        assert_eq!(jar.remove_expired(1_060), 1);
        assert!(jar.is_empty());

        jar.store("b=2", "https://example.com/", None, 0).unwrap();
        jar.store("b=2; Max-Age=0", "https://example.com/", None, 0)
            .unwrap();
        assert!(jar.is_empty());
    }

    #[test]
    fn path_scoping() {
        let mut jar = CookieJar::new();
        jar.store("a=1; Path=/app", "https://example.com/app/x", None, 0)
            .unwrap();
        assert!(jar
            .request_header("https://example.com/app", None, 0)
            .is_some());
        assert!(jar
            .request_header("https://example.com/app/deep", None, 0)
            .is_some());
        assert!(jar
            .request_header("https://example.com/apple", None, 0)
            .is_none());
        assert!(jar.request_header("https://example.com/", None, 0).is_none());
    }

    #[test]
    fn default_path_is_request_directory() {
        assert_eq!(default_path("/a/b/c"), "/a/b");
        assert_eq!(default_path("/a"), "/");
        assert_eq!(default_path("/"), "/");
    }

    #[test]
    fn partitioned_cookies_are_isolated_by_top_level_site() {
        let a = site("https://news.example/");
        let b = site("https://shop.example/");
        let mut jar = CookieJar::new();
        jar.store(
            "embed=1; Secure; SameSite=None; Partitioned",
            "https://widget.test/",
            Some(&a),
            0,
        )
        .unwrap();
        assert!(jar
            .request_header("https://widget.test/", Some(&a), 0)
            .is_some());
        assert!(jar
            .request_header("https://widget.test/", Some(&b), 0)
            .is_none());
        assert!(jar.request_header("https://widget.test/", None, 0).is_none());
        assert_eq!(jar.clear_partition(&a), 1);
        assert!(jar.is_empty());
    }

    #[test]
    fn unpartitioned_cookies_are_visible_everywhere() {
        let a = site("https://news.example/");
        let mut jar = CookieJar::new();
        jar.store("c=1; Secure", "https://widget.test/", None, 0)
            .unwrap();
        assert!(jar
            .request_header("https://widget.test/", Some(&a), 0)
            .is_some());
    }

    #[test]
    fn partitioned_requires_secure() {
        let a = site("https://news.example/");
        let mut jar = CookieJar::new();
        assert_eq!(
            jar.store("e=1; Partitioned", "https://widget.test/", Some(&a), 0),
            Err(CookieError::PartitionedWithoutSecure)
        );
    }

    #[test]
    fn re_setting_replaces_instead_of_duplicating() {
        let mut jar = CookieJar::new();
        jar.store("a=1", "https://example.com/", None, 0).unwrap();
        jar.store("a=2", "https://example.com/", None, 0).unwrap();
        assert_eq!(jar.len(), 1);
        assert_eq!(
            jar.request_header("https://example.com/", None, 0).as_deref(),
            Some("a=2")
        );
    }
}
