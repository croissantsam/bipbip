//! Content-Security-Policy: the part that decides whether a script may run.
//!
//! Phase-5 subset (ADR 0010): `script-src`, falling back to `default-src`, with
//! `'none'`, `'self'`, `'unsafe-inline'`, `*`, a scheme (`https:`), a host
//! (`a.example`, `*.a.example`, `https://a.example:8443`) or an exact origin.
//! Nonces, hashes, `'strict-dynamic'`, `'unsafe-eval'` and reporting are ignored,
//! so a policy that relies on them restricts only what the sources it lists
//! allow — it never allows more.

use swiftforge_net::csp::Source;

/// The script part of a document's policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptPolicy {
    sources: Vec<Source>,
    inline: bool,
}

impl ScriptPolicy {
    /// Parse a policy list (headers may be comma-separated): the first policy
    /// that says anything about scripts is the one enforced. `None` when no
    /// policy addresses scripts at all.
    pub fn parse(text: &str) -> Option<ScriptPolicy> {
        text.split(',').find_map(Self::parse_one)
    }

    fn parse_one(text: &str) -> Option<ScriptPolicy> {
        let mut sources: Option<Vec<Source>> = None;
        let mut inline = false;
        for directive in text.split(';') {
            let mut tokens = directive.split_whitespace();
            let Some(name) = tokens.next() else { continue };
            match name.to_ascii_lowercase().as_str() {
                "script-src" => {}
                // `script-src` wins when both are present.
                "default-src" if sources.is_none() => {}
                _ => continue,
            }
            let mut list = Vec::new();
            for token in tokens {
                match token.to_ascii_lowercase().as_str() {
                    // `'none'` on its own allows nothing.
                    "'none'" => {}
                    "'self'" => list.push(Source::SelfOrigin),
                    "*" => list.push(Source::Any),
                    "'unsafe-inline'" => inline = true,
                    // Any other keyword (nonce, hash, 'strict-dynamic', …) is not
                    // a source and does not widen the policy.
                    _ if token.starts_with('\'') => {}
                    _ => {
                        if let Some(source) = Source::parse(token) {
                            list.push(source);
                        }
                    }
                }
            }
            sources = Some(list);
        }
        sources.map(|sources| ScriptPolicy { sources, inline })
    }

    /// Whether an inline `<script>` may run.
    pub fn allows_inline(&self) -> bool {
        self.inline
    }

    /// Whether the script at `url` may load in a document at `page_url`.
    pub fn allows_url(&self, url: &str, page_url: &str) -> bool {
        self.sources
            .iter()
            .any(|source| source.matches(url, page_url))
    }
}

/// Which URLs a document may load into a frame: `frame-src`, falling back to
/// `child-src` then `default-src`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePolicy {
    sources: Vec<Source>,
}

impl FramePolicy {
    pub fn parse(policy_list: &str) -> Option<FramePolicy> {
        swiftforge_net::csp::directive(
            policy_list,
            &["frame-src", "child-src", "default-src"],
        )
        .map(|directive| FramePolicy {
            sources: directive.sources,
        })
    }

    /// Whether a frame may load `url` in a document at `page_url`.
    pub fn allows_url(&self, url: &str, page_url: &str) -> bool {
        self.sources
            .iter()
            .any(|source| source.matches(url, page_url))
    }
}

/// A document's policy for one kind of subresource it loads passively
/// (`img-src`, `style-src`), with `default-src` as fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubresourcePolicy {
    sources: Vec<Source>,
    /// The directive that decided, for the console message.
    directive: &'static str,
    /// Whether inline content of this kind is allowed (`'unsafe-inline'`).
    inline: bool,
}

impl SubresourcePolicy {
    /// Which URLs a document may load as images.
    pub fn images(policy_list: &str) -> Option<SubresourcePolicy> {
        Self::parse(policy_list, "img-src")
    }

    /// Which URLs a document may load as stylesheets.
    pub fn styles(policy_list: &str) -> Option<SubresourcePolicy> {
        Self::parse(policy_list, "style-src")
    }

    fn parse(policy_list: &str, directive: &'static str) -> Option<SubresourcePolicy> {
        swiftforge_net::csp::directive(policy_list, &[directive, "default-src"]).map(|found| {
            SubresourcePolicy {
                sources: found.sources,
                directive: found.name,
                inline: found.inline,
            }
        })
    }

    pub fn directive(&self) -> &'static str {
        self.directive
    }

    /// Whether inline content of this kind may be used — a `<style>` block or a
    /// `style` attribute needs `'unsafe-inline'`.
    pub fn allows_inline(&self) -> bool {
        self.inline
    }

    /// Whether `url` may load in a document at `page_url`.
    pub fn allows_url(&self, url: &str, page_url: &str) -> bool {
        self.sources
            .iter()
            .any(|source| source.matches(url, page_url))
    }
}
