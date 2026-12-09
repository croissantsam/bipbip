//! A file:// fetcher for local fixtures and mirrored suites. Reads from disk
//! under a configured root directory; content-type is guessed by extension.

use std::path::{Path, PathBuf};

use crate::fetcher::{FetchError, Fetcher, RedirectPolicy};
use crate::response::Response;

/// Fetcher that resolves `file://` URLs (and bare paths) under a root dir.
pub struct FileFetcher {
    root: PathBuf,
}

impl FileFetcher {
    pub fn new(root: impl AsRef<Path>) -> Self {
        FileFetcher { root: root.as_ref().to_path_buf() }
    }

    fn to_path(&self, url: &str) -> PathBuf {
        let rel = url.strip_prefix("file://").unwrap_or(url);
        let rel = rel.strip_prefix('/').unwrap_or(rel);
        // Normalize "." and ".." segments lexically.
        let mut parts: Vec<&str> = Vec::new();
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        let mut path = self.root.join(parts.join("/"));
        // A URL that names a directory serves its `index.html`, as a static
        // host does. An iframe `src` with a trailing slash (an app root such
        // as `perf.webkit.org/public/v3/`) is a directory, not a file: reading
        // it as a file fails and the frame would load empty.
        if path.is_dir() {
            path.push("index.html");
        }
        path
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") | Some("htm") => "text/html",
        Some("css") => "text/css",
        Some("mjs") | Some("js") => "application/javascript",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}

impl Fetcher for FileFetcher {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        let path = self.to_path(url);
        match std::fs::read(&path) {
            Ok(body) => Ok(Response {
                status: 200,
                url: url.to_string(),
                headers: vec![("content-type".into(), content_type(&path).into())],
                body,
            }),
            Err(e) => Err(FetchError::Transport(format!("{}: {e}", path.display()))),
        }
    }
}
