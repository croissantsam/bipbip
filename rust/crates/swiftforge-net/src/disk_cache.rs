//! A bounded disk cache under the user's cache directory.
//!
//! Entries live in one directory per origin and one file per URL. A lookup
//! derives the directory from the URL it was asked for, so an entry cannot
//! answer another origin's request: there is no shared key space to collide in,
//! and a file moved by hand into the wrong directory is still rejected, because
//! the URL stored inside it must match the one asked for.
//!
//! The cache writes to the user's disk, so it is bounded twice: a single entry
//! larger than the limit is not kept, and after every write the oldest entries
//! are removed until the total is under the limit again.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use url::Url;

use crate::response::{Resource, Response};

/// The first line of a cache file. A file without it is not ours: a newer
/// format must not be read as this one.
const MAGIC: &str = "SFDISKCACHE1";

/// The default budget: 64 MiB of cached responses.
pub const DEFAULT_LIMIT: u64 = 64 * 1024 * 1024;

/// A failure to store or remove an entry. A read miss is `None`, never an
/// error: a missing or unreadable file is a cache miss.
#[derive(Debug)]
pub enum CacheError {
    Io(std::io::Error),
    BadUrl(String),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CacheError::Io(e) => write!(f, "cache io: {e}"),
            CacheError::BadUrl(url) => write!(f, "not a cacheable url: {url}"),
        }
    }
}

impl std::error::Error for CacheError {}

impl From<std::io::Error> for CacheError {
    fn from(e: std::io::Error) -> Self {
        CacheError::Io(e)
    }
}

/// One stored response, as read back from disk.
#[derive(Debug, Clone)]
pub struct StoredEntry {
    pub url: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub stored_at: i64,
    pub body: Vec<u8>,
}

impl StoredEntry {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn etag(&self) -> Option<&str> {
        self.header("etag")
    }

    pub fn last_modified(&self) -> Option<&str> {
        self.header("last-modified")
    }

    /// The validators a revalidation may quote back to the server.
    pub fn validators(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(etag) = self.header("etag") {
            out.push(("if-none-match".to_string(), etag.to_string()));
        }
        if let Some(modified) = self.header("last-modified") {
            out.push(("if-modified-since".to_string(), modified.to_string()));
        }
        out
    }

    /// The stored answer a `304` stands for: the server confirmed the body it
    /// has not sent again, so the caller gets the stored bytes under the fresh
    /// headers. A `304` itself has no body to render.
    pub fn answered_with(&self, response: &Response) -> Response {
        let mut headers = self.headers.clone();
        for (name, value) in &response.headers {
            match headers
                .iter_mut()
                .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            {
                Some(slot) => slot.1 = value.clone(),
                None => headers.push((name.clone(), value.clone())),
            }
        }
        Response {
            status: self.status,
            url: response.url.clone(),
            headers,
            body: self.body.clone(),
        }
    }

    /// The entry as a decoded resource.
    pub fn resource(&self) -> Resource {
        Response {
            status: self.status,
            url: self.url.clone(),
            headers: self.headers.clone(),
            body: self.body.clone(),
        }
        .into_resource()
    }
}

/// A cache directory plus its size budget.
#[derive(Debug, Clone)]
pub struct DiskCache {
    root: PathBuf,
    limit_bytes: u64,
}

impl DiskCache {
    /// A cache rooted at `root`, bounded by `limit_bytes`.
    pub fn new(root: impl Into<PathBuf>, limit_bytes: u64) -> Self {
        DiskCache {
            root: root.into(),
            limit_bytes,
        }
    }

    /// The cache the browser uses: `SF_CACHE_DIR` when it is set, otherwise the
    /// user's cache directory for this application.
    pub fn from_env(limit_bytes: u64) -> Self {
        match std::env::var_os("SF_CACHE_DIR") {
            Some(dir) => DiskCache::new(PathBuf::from(dir), limit_bytes),
            None => DiskCache::new(default_root(), limit_bytes),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn limit_bytes(&self) -> u64 {
        self.limit_bytes
    }

    /// Store `response` for `url` at logical time `now`, then enforce the
    /// budget.
    pub fn put(&self, url: &str, response: &Response, now: i64) -> Result<(), CacheError> {
        let Some(path) = self.path_for(url) else {
            return Err(CacheError::BadUrl(url.to_string()));
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serialize(url, response, now);
        // A body beyond the whole budget would evict everything and then itself:
        // refuse it instead of emptying the cache for one resource.
        if bytes.len() as u64 > self.limit_bytes {
            return Ok(());
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        fs::write(&tmp, &bytes)?;
        fs::rename(&tmp, &path)?;
        self.enforce_limit();
        Ok(())
    }

    /// Read the stored entry for `url`, if one exists and still names `url`.
    pub fn get(&self, url: &str) -> Option<StoredEntry> {
        let path = self.path_for(url)?;
        let bytes = fs::read(path).ok()?;
        let entry = parse(&bytes)?;
        (entry.url == url).then_some(entry)
    }

    /// Remove the entry for `url`; `true` when a file was there.
    pub fn remove(&self, url: &str) -> bool {
        match self.path_for(url) {
            Some(path) => fs::remove_file(path).is_ok(),
            None => false,
        }
    }

    /// The total size of every entry on disk.
    pub fn total_bytes(&self) -> u64 {
        files_under(&self.root).iter().map(|(_, size, _)| size).sum()
    }

    /// How many entries are on disk.
    pub fn len(&self) -> usize {
        files_under(&self.root).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drop the oldest entries until the total fits the budget.
    pub fn enforce_limit(&self) {
        let mut files = files_under(&self.root);
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        if total <= self.limit_bytes {
            return;
        }
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in files {
            if total <= self.limit_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }

    /// Where `url` is stored: one directory per origin, one file per URL.
    fn path_for(&self, url: &str) -> Option<PathBuf> {
        let parsed = Url::parse(url).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();
        let port = parsed.port_or_known_default()?;
        let origin_dir = format!("{}__{}__{port}", parsed.scheme(), sanitize(&host));
        Some(self.root.join(origin_dir).join(format!("{:016x}.entry", hash(url))))
    }
}

/// Seconds on the system clock; the cache stamps entries with this.
pub fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        home.join("Library/Caches/SwiftForge/net")
    } else {
        home.join(".cache/swiftforge/net")
    }
}

fn sanitize(host: &str) -> String {
    host.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn hash(value: &str) -> u64 {
    // SipHash keys the file name. It is not stable across Rust versions, which
    // only costs a cache miss on an upgrade, never a wrong answer: the stored
    // URL is checked on read.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn serialize(url: &str, response: &Response, now: i64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(MAGIC.as_bytes());
    out.push(b'\n');
    out.extend(format!("url: {url}\n").as_bytes());
    out.extend(format!("status: {}\n", response.status).as_bytes());
    out.extend(format!("stored-at: {now}\n").as_bytes());
    for (name, value) in &response.headers {
        // A header value cannot contain a newline; a transport that let one
        // through would corrupt the file, so it is flattened here.
        let value = value.replace(['\r', '\n'], " ");
        out.extend(format!("h:{name}: {value}\n").as_bytes());
    }
    out.push(b'\n');
    out.extend_from_slice(&response.body);
    out
}

fn parse(bytes: &[u8]) -> Option<StoredEntry> {
    let split = bytes.windows(2).position(|w| w == b"\n\n")?;
    let head = std::str::from_utf8(&bytes[..split]).ok()?;
    let mut lines = head.lines();
    if lines.next()? != MAGIC {
        return None;
    }
    let mut url = None;
    let mut status = 200;
    let mut stored_at = 0;
    let mut headers = Vec::new();
    for line in lines {
        if let Some(value) = line.strip_prefix("url: ") {
            url = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("status: ") {
            status = value.parse().ok()?;
        } else if let Some(value) = line.strip_prefix("stored-at: ") {
            stored_at = value.parse().ok()?;
        } else if let Some(rest) = line.strip_prefix("h:") {
            let (name, value) = rest.split_once(": ")?;
            headers.push((name.to_string(), value.to_string()));
        }
    }
    Some(StoredEntry {
        url: url?,
        status,
        headers,
        stored_at,
        body: bytes[split + 2..].to_vec(),
    })
}

/// Every entry file under `root`, with its size and modification time.
fn files_under(root: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    collect(root, &mut out);
    out
}

fn collect(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("entry") {
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            out.push((path, meta.len(), modified));
        }
    }
}
