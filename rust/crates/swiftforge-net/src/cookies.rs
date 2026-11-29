//! A minimal in-memory cookie jar (M3 scope: name=value, path, expiry).

use std::collections::HashMap;

/// A stored cookie.
#[derive(Debug, Clone)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// Expiry as seconds since the Unix epoch, if persistent.
    pub expires: Option<i64>,
}

/// An in-memory cookie store keyed by (domain, path, name).
#[derive(Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn new() -> Self {
        CookieJar::default()
    }

    /// Parse a `Set-Cookie` header value and store it.
    pub fn set_from_header(&mut self, header: &str, request_url: &str) {
        let parts: Vec<&str> = header.split(';').map(|s| s.trim()).collect();
        if parts.is_empty() {
            return;
        }
        let nv: Vec<&str> = parts[0].splitn(2, '=').collect();
        if nv.len() != 2 {
            return;
        }
        let name = nv[0].trim().to_string();
        let value = nv[1].trim().to_string();

        let domain = host_of(request_url).unwrap_or_default();
        let mut path = "/".to_string();
        let mut expires = None;
        for attr in &parts[1..] {
            let lower = attr.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("path=") {
                path = v.to_string();
            } else if let Some(v) = lower.strip_prefix("expires=") {
                // M3: parse only simple date forms is out of scope; store raw.
                let _ = v;
            } else if lower.starts_with("max-age=") {
                // Treat as session cookie for now (no real clock in engine).
                expires = None;
            }
        }

        self.cookies.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
        self.cookies.push(Cookie {
            name,
            value,
            domain,
            path,
            expires,
        });
    }

    /// Build a `Cookie` request header value for the given URL, if any match.
    pub fn header_for(&self, url: &str) -> Option<String> {
        let host = host_of(url)?;
        let path = path_of(url);
        let matches: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| domain_matches(&c.domain, &host) && path_matches(&c.path, &path))
            .collect();
        if matches.is_empty() {
            None
        } else {
            Some(
                matches
                    .iter()
                    .map(|c| format!("{}={}", c.name, c.value))
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        }
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .map(|u| u.host_str().unwrap_or("").to_string())
}

fn path_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .map(|u| u.path().to_string())
        .unwrap_or_else(|| "/".to_string())
}

fn domain_matches(cookie_domain: &str, host: &str) -> bool {
    host == cookie_domain || host.ends_with(&format!(".{cookie_domain}"))
}

fn path_matches(cookie_path: &str, req_path: &str) -> bool {
    if cookie_path == "/" {
        return true;
    }
    req_path == cookie_path || req_path.starts_with(&format!("{cookie_path}/"))
}

/// Unused import guard for HashMap in future.
#[allow(dead_code)]
type _Unused = HashMap<String, String>;