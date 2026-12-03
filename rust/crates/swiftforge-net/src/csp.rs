//! CSP source matching, shared by the policies that need it: which sources a
//! document allows for its scripts (`script-src`, in the page crate) and which
//! documents may embed it (`frame-ancestors`).
//!
//! Phase-5 subset (ADR 0010): `'none'`, `'self'`, `*`, a scheme (`https:`), a
//! host with optional scheme and port (`a.example`, `*.a.example`,
//! `https://a.example:8443`). Nonces, hashes, `'strict-dynamic'` and other
//! keywords are ignored, so a policy that relies on them never widens.

use swiftforge_origin::Origin;

/// One entry of a policy's source list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Any,
    Scheme(String),
    Host {
        host: String,
        any_subdomain: bool,
        scheme: Option<String>,
        port: Option<u16>,
    },
    /// `'self'`: the document's own origin.
    SelfOrigin,
}

impl Source {
    pub fn parse(token: &str) -> Option<Source> {
        if token.is_empty() {
            return None;
        }
        // A bare scheme: `https:`, `data:`.
        if let Some(scheme) = token.strip_suffix(':') {
            if !scheme.contains('/') && !scheme.contains('.') {
                return Some(Source::Scheme(scheme.to_ascii_lowercase()));
            }
        }
        let (scheme, rest) = match token.split_once("://") {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
            None => (None, token),
        };
        let authority = rest.split('/').next().unwrap_or(rest);
        let (host_port, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                (host, port.parse().ok())
            }
            _ => (authority, None),
        };
        let (any_subdomain, host) = match host_port.strip_prefix("*.") {
            Some(host) => (true, host),
            None if host_port == "*" => return Some(Source::Any),
            None => (false, host_port),
        };
        if host.is_empty() {
            return None;
        }
        Some(Source::Host {
            host: host.to_ascii_lowercase(),
            any_subdomain,
            scheme,
            port,
        })
    }

    /// Whether a request to `url` matches, read on behalf of a document at
    /// `document_url` (which is what `'self'` names).
    pub fn matches(&self, url: &str, document_url: &str) -> bool {
        match self {
            Source::Any => true,
            Source::SelfOrigin => {
                match (Origin::parse(url).ok(), Origin::parse(document_url).ok()) {
                    (Some(target), Some(document)) => target.is_same_origin(&document),
                    _ => false,
                }
            }
            Source::Scheme(scheme) => scheme_of(url).as_deref() == Some(scheme.as_str()),
            Source::Host {
                host,
                any_subdomain,
                scheme,
                port,
            } => {
                let Ok(target) = Origin::parse(url) else {
                    return false;
                };
                let Some((target_scheme, target_host, target_port)) = target.tuple() else {
                    return false;
                };
                if let Some(scheme) = scheme {
                    if !target_scheme.as_str().eq_ignore_ascii_case(scheme) {
                        return false;
                    }
                }
                if let Some(port) = port {
                    if *port != target_port {
                        return false;
                    }
                }
                let host_lower = target_host.to_ascii_lowercase();
                // `*.example.com` matches subdomains only, never `example.com`.
                if *any_subdomain {
                    host_lower.ends_with(&format!(".{host}"))
                } else {
                    host_lower == *host
                }
            }
        }
    }
}

/// `frame-ancestors`: which documents may embed this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameAncestors {
    sources: Vec<Source>,
}

impl FrameAncestors {
    /// Parse a policy list (headers may be comma-separated). `None` when no
    /// policy mentions `frame-ancestors`, which means framing is unrestricted —
    /// unlike `script-src`, there is no `default-src` fallback.
    pub fn parse(policy_list: &str) -> Option<FrameAncestors> {
        directive(policy_list, &["frame-ancestors"])
            .map(|directive| FrameAncestors { sources: directive.sources })
    }

    /// Whether `ancestor_url` may embed the document served at `document_url`.
    pub fn allows(&self, ancestor_url: &str, document_url: &str) -> bool {
        self.sources
            .iter()
            .any(|source| source.matches(ancestor_url, document_url))
    }
}

/// Whether a document's response headers refuse to be framed by `ancestors`
/// (outermost first). Every ancestor must be allowed: a document that lists only
/// its immediate parent can still forbid the tab two levels up.
/// `Some(header value)` when they refuse, for the console message.
pub fn framing_refused(
    headers: &[(String, String)],
    ancestors: &[&str],
    document: &str,
) -> Option<String> {
    let policies: Vec<String> = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
        .map(|(_, value)| value.clone())
        .collect();
    if policies.is_empty() {
        return None;
    }
    let joined = policies.join(", ");
    let policy = FrameAncestors::parse(&joined)?;
    if ancestors.iter().all(|ancestor| policy.allows(ancestor, document)) {
        None
    } else {
        Some(joined)
    }
}

fn scheme_of(url: &str) -> Option<String> {
    url.split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase())
}

/// A document's `connect-src` policy: which URLs its script may reach with
/// `fetch` (falling back to `default-src`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectPolicy {
    sources: Vec<Source>,
}

impl ConnectPolicy {
    /// `None` when no policy says anything about connections.
    pub fn parse(policy_list: &str) -> Option<ConnectPolicy> {
        directive(policy_list, &["connect-src", "default-src"]).map(|directive| ConnectPolicy {
            sources: directive.sources,
        })
    }

    /// Whether a request to `url` may be made from a document at `page_url`.
    pub fn allows_url(&self, url: &str, page_url: &str) -> bool {
        self.sources
            .iter()
            .any(|source| source.matches(url, page_url))
    }
}

/// One directive as the policy wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// The directive that matched, not the one asked for, so a message can name
    /// the real rule.
    pub name: &'static str,
    pub sources: Vec<Source>,
    /// Whether the directive allowed inline content (`'unsafe-inline'`).
    pub inline: bool,
}

/// The first of `names` (in that priority order) that the first policy in
/// `policy_list` naming one of them lists. `None` when none does, so the caller
/// can leave the destination unrestricted.
pub fn directive(policy_list: &str, names: &[&'static str]) -> Option<Directive> {
    for policy in policy_list.split(',') {
        for name in names {
            if let Some((sources, inline)) = directive_in(policy, name) {
                return Some(Directive {
                    name,
                    sources,
                    inline,
                });
            }
        }
    }
    None
}

fn directive_in(policy: &str, name: &'static str) -> Option<(Vec<Source>, bool)> {
    for directive in policy.split(';') {
        let mut tokens = directive.split_whitespace();
        let Some(dir) = tokens.next() else { continue };
        if !dir.eq_ignore_ascii_case(name) {
            continue;
        }
        let mut list = Vec::new();
        let mut inline = false;
        for token in tokens {
            match token.to_ascii_lowercase().as_str() {
                // `'none'` on its own allows nothing.
                "'none'" => {}
                "'self'" => list.push(Source::SelfOrigin),
                "*" => list.push(Source::Any),
                "'unsafe-inline'" => inline = true,
                // Any other keyword (nonce, hash, 'strict-dynamic', …) is not a
                // source and does not widen the policy.
                _ if token.starts_with('\'') => {}
                _ => {
                    if let Some(source) = Source::parse(token) {
                        list.push(source);
                    }
                }
            }
        }
        return Some((list, inline));
    }
    None
}
