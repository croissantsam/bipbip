//! COOP and COEP: when two documents may share memory.
//!
//! A document is cross-origin isolated only when its response carries both
//! `Cross-Origin-Opener-Policy: same-origin` and a cross-origin embedder policy
//! (`require-corp`, or `credentialless`, which browsers treat the same for
//! `SharedArrayBuffer`). Either one alone is not enough: COOP without COEP still
//! lets a cross-origin image read memory through a shared texture, and COEP
//! without COOP still lets an opener script reach the document.
//!
//! This module *reads* the headers and answers the question. Whether the
//! isolated global exists is the binding layer's decision, so a parse bug here
//! cannot hand out shared memory by itself.

/// `Cross-Origin-Opener-Policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossOriginOpenerPolicy {
    /// No isolation; the default.
    UnsafeNone,
    /// Other origins cannot keep a reference to this document's `BrowsingContext`.
    SameOrigin,
    /// Same-origin documents get a reference, cross-origin ones do not.
    SameOriginAllowPopups,
    /// Popups opened here never get an opener reference.
    NoopenerAllowPopups,
}

/// `Cross-Origin-Embedder-Policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossOriginEmbedderPolicy {
    /// No policy; cross-origin resources load without a CORS check.
    UnsafeNone,
    /// Every cross-origin resource must opt in with CORP or CORS.
    RequireCorp,
    /// Cross-origin resources load without credentials, which is enough for
    /// isolation in Chrome and Firefox.
    Credentialless,
}

/// The two policies of one response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IsolationPolicy {
    pub opener: CrossOriginOpenerPolicy,
    pub embedder: CrossOriginEmbedderPolicy,
}

impl IsolationPolicy {
    /// Read both headers from a response's header list.
    ///
    /// Like `Referrer-Policy`, a header value is a list: the last token the
    /// engine understands wins, and an unknown token never cancels an earlier
    /// one. A second header line is one more list item.
    pub fn from_headers(headers: &[(String, String)]) -> IsolationPolicy {
        let mut policy = IsolationPolicy::default();
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("cross-origin-opener-policy") {
                if let Some(opener) = value
                    .split(',')
                    .filter_map(|token| CrossOriginOpenerPolicy::parse(token))
                    .last()
                {
                    policy.opener = opener;
                }
            } else if name.eq_ignore_ascii_case("cross-origin-embedder-policy") {
                if let Some(embedder) = value
                    .split(',')
                    .filter_map(|token| CrossOriginEmbedderPolicy::parse(token))
                    .last()
                {
                    policy.embedder = embedder;
                }
            }
        }
        policy
    }

    /// Whether the pair enables cross-origin isolation (and therefore
    /// `SharedArrayBuffer`, `Atomics.wait` and `performance.measureUserAgentSpecificMemory`).
    pub fn cross_origin_isolated(&self) -> bool {
        self.opener == CrossOriginOpenerPolicy::SameOrigin
            && self.embedder != CrossOriginEmbedderPolicy::UnsafeNone
    }
}

impl Default for CrossOriginOpenerPolicy {
    fn default() -> Self {
        CrossOriginOpenerPolicy::UnsafeNone
    }
}

impl Default for CrossOriginEmbedderPolicy {
    fn default() -> Self {
        CrossOriginEmbedderPolicy::UnsafeNone
    }
}

impl CrossOriginOpenerPolicy {
    /// Parse one header token, case-insensitively. An unknown token is `None`:
    /// the spec has the UA ignore it, never guess.
    pub fn parse(token: &str) -> Option<CrossOriginOpenerPolicy> {
        match token.trim().to_ascii_lowercase().as_str() {
            "unsafe-none" => Some(CrossOriginOpenerPolicy::UnsafeNone),
            "same-origin" => Some(CrossOriginOpenerPolicy::SameOrigin),
            "same-origin-allow-popups" => Some(CrossOriginOpenerPolicy::SameOriginAllowPopups),
            "noopener-allow-popups" => Some(CrossOriginOpenerPolicy::NoopenerAllowPopups),
            _ => None,
        }
    }

    /// The wire token.
    pub fn as_str(&self) -> &'static str {
        match self {
            CrossOriginOpenerPolicy::UnsafeNone => "unsafe-none",
            CrossOriginOpenerPolicy::SameOrigin => "same-origin",
            CrossOriginOpenerPolicy::SameOriginAllowPopups => "same-origin-allow-popups",
            CrossOriginOpenerPolicy::NoopenerAllowPopups => "noopener-allow-popups",
        }
    }
}

impl CrossOriginEmbedderPolicy {
    /// Parse one header token, case-insensitively. An unknown token is `None`.
    pub fn parse(token: &str) -> Option<CrossOriginEmbedderPolicy> {
        match token.trim().to_ascii_lowercase().as_str() {
            "unsafe-none" => Some(CrossOriginEmbedderPolicy::UnsafeNone),
            "require-corp" => Some(CrossOriginEmbedderPolicy::RequireCorp),
            "credentialless" => Some(CrossOriginEmbedderPolicy::Credentialless),
            _ => None,
        }
    }

    /// The wire token.
    pub fn as_str(&self) -> &'static str {
        match self {
            CrossOriginEmbedderPolicy::UnsafeNone => "unsafe-none",
            CrossOriginEmbedderPolicy::RequireCorp => "require-corp",
            CrossOriginEmbedderPolicy::Credentialless => "credentialless",
        }
    }
}

/// Convenience: whether these response headers make the document cross-origin
/// isolated.
pub fn cross_origin_isolated(headers: &[(String, String)]) -> bool {
    IsolationPolicy::from_headers(headers).cross_origin_isolated()
}
