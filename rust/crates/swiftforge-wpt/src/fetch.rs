//! A `Fetcher` that answers from a WPT checkout on disk.
//!
//! The checkout is served under one origin, so the engine runs its normal path
//! for a reftest: relative URLs resolve against the test's URL, `<link
//! rel="stylesheet">` and `@font-face` sources load through the resource
//! scheduler, and a support file is fetched the way the web would fetch it.
//! Nothing about the document is rewritten before the engine sees it.

use std::path::{Path, PathBuf};

use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};

/// The origin the checkout is served under.
pub const ORIGIN: &str = "http://wpt.test";

/// Answers a request for `ORIGIN/<path>` with `root/<path>`.
#[derive(Debug, Clone)]
pub struct DiskFetcher {
    root: PathBuf,
}

impl DiskFetcher {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        DiskFetcher { root: root.into() }
    }

    /// The file a URL names, when it names one inside the checkout.
    ///
    /// `..` is resolved, not refused: a WPT test names its reference as
    /// `../../reference/…`, which is inside the checkout. The resolved path is
    /// still checked against the root, so a URL cannot read outside it.
    pub fn file_for(&self, url: &str) -> Option<PathBuf> {
        let rest = url.strip_prefix(ORIGIN)?.strip_prefix('/')?;
        let rest = rest.split(['?', '#']).next().unwrap_or(rest);
        let mut parts: Vec<String> = Vec::new();
        for part in rest.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(percent_decode(other)),
            }
        }
        let mut path = self.root.clone();
        for part in parts {
            path.push(part);
        }
        path.starts_with(&self.root).then_some(path)
    }
}

impl Fetcher for DiskFetcher {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        let Some(path) = self.file_for(url) else {
            return Err(FetchError::Transport(format!("not in the checkout: {url}")));
        };
        let body = std::fs::read(&path)
            .map_err(|error| FetchError::Transport(format!("{}: {error}", path.display())))?;
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![(
                "content-type".to_string(),
                content_type(&path).to_string(),
            )],
            body,
        })
    }
}

/// Decode the `%XX` escapes a URL path uses, so `a%20b.html` names `a b.html`.
fn percent_decode(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The content type a checkout file is served with, by extension.
fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "html" | "htm" | "xht" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}
