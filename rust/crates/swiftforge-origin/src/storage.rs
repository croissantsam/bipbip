//! Origin-partitioned storage: Cache Storage and the origin private file
//! system (OPFS), bound by a quota.
//!
//! Storage lives in the browser process, not in the sandboxed renderer: a
//! renderer asks and the browser answers (ADR 0010). This module is the answer
//! side. Every entry is keyed by the *serialized origin first*, so a lookup can
//! never cross an origin boundary — including two sites that opened a cache
//! with the same name.
//!
//! An opaque origin (`file:`, `data:`, `blob:`) gets no storage at all: its
//! [`Origin::key`] is `null`-like, so a shared bucket would let one local file
//! read another's entries. The spec answers `SecurityError` there, and so does
//! [`StorageError::OpaqueOrigin`].
//!
//! A quota refusal changes nothing: the bytes being replaced are freed first,
//! and a write that does not fit leaves the store exactly as it was. Eviction
//! is never a silent side effect of a write.
//!
//! OPFS files are written through to disk when a manager has a root directory
//! ([`StorageManager::open_in`]), so a later document — and a later process —
//! reads them back. Cache Storage entries are in memory until the disk cache
//! stream lands; that limit is real and is not pretended away.
//!
//! IndexedDB records ([`StorageManager::idb_put`]) share the same partition, the
//! same quota and the same all-or-nothing rule. A record's value is opaque bytes:
//! the binding decides how a JS value is encoded, and this module only counts and
//! bounds what it stores. A record costs its key and its value, and replacing a
//! record frees the bytes of the one it replaces before the quota is checked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Origin;

/// One origin's storage budget: 64 MiB, the order of magnitude a browser gives
/// a site before it asks the user for more.
pub const MAX_ORIGIN_BYTES: usize = 64 * 1024 * 1024;

/// The whole browser's storage budget: 512 MiB.
pub const MAX_TOTAL_BYTES: usize = 512 * 1024 * 1024;

/// The per-origin budget, with an optional `SF_STORAGE_QUOTA_BYTES` override.
///
/// The knob is for a host that sets a tighter policy without a rebuild, and for
/// a test that must fill a budget in a few writes instead of 64 MiB. A value
/// that is not a positive integer is ignored: a typo must never become a
/// zero-byte store that refuses every page.
pub fn origin_limit_from_environment() -> usize {
    std::env::var("SF_STORAGE_QUOTA_BYTES")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|bytes| *bytes > 0)
        .unwrap_or(MAX_ORIGIN_BYTES)
}

/// A refused storage operation. A refusal never half-applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    /// An opaque origin has no storage (the spec's `SecurityError`).
    OpaqueOrigin,
    /// The write does not fit. `used` is the total before the write.
    QuotaExceeded { used: usize, limit: usize },
    /// The named cache was never opened.
    NoSuchCache(String),
    /// A file path is not a plain relative path inside the origin's tree.
    InvalidPath(String),
    /// The host's disk refused a write or a read that OPFS needs.
    Io(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::OpaqueOrigin => write!(f, "an opaque origin has no storage"),
            StorageError::QuotaExceeded { used, limit } => {
                write!(f, "the storage quota is exceeded ({used} of {limit} bytes)")
            }
            StorageError::NoSuchCache(name) => write!(f, "no cache named {name}"),
            StorageError::InvalidPath(path) => write!(f, "invalid path: {path}"),
            StorageError::Io(e) => write!(f, "storage i/o: {e}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// A response a cache holds: enough to answer a fetch with the network off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl StoredResponse {
    /// A response with a status and a `content-type`.
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        StoredResponse {
            status,
            headers: vec![("content-type".to_string(), content_type.to_string())],
            body: body.into(),
        }
    }

    /// Add one response header (keeping any earlier one with the same name).
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// The first header with this name, case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// What this entry costs its origin's quota: the body plus its headers.
    pub fn bytes(&self) -> usize {
        self.body.len()
            + self
                .headers
                .iter()
                .map(|(n, v)| n.len() + v.len())
                .sum::<usize>()
    }
}

/// The key Cache Storage matches on: the method and the request URL. The URL is
/// compared as the caller supplied it, because normalizing here would let two
/// spellings of one URL become two entries and hide a duplicate write.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CacheKey {
    pub method: String,
    pub url: String,
}

impl CacheKey {
    /// A `GET` key for `url`.
    pub fn get(url: &str) -> Self {
        CacheKey::new("GET", url)
    }

    /// A key for `method` (upper-cased, as the HTTP method is case-insensitive).
    pub fn new(method: &str, url: &str) -> Self {
        CacheKey {
            method: method.to_ascii_uppercase(),
            url: url.to_string(),
        }
    }
}

/// One named cache: its entries, keyed by request.
#[derive(Debug, Default)]
struct Cache {
    entries: BTreeMap<CacheKey, StoredResponse>,
}

/// One origin's storage: its caches, its files, its IndexedDB records and the
/// bytes all of them cost.
#[derive(Debug, Default)]
struct Partition {
    caches: BTreeMap<String, Cache>,
    files: BTreeMap<String, Vec<u8>>,
    /// IndexedDB records: `<database>/<store>` → encoded key → encoded value.
    records: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// IndexedDB database versions, by name. A version is metadata and costs no
    /// quota; a database that was never created has none.
    versions: BTreeMap<String, u64>,
    /// Running total in bytes. Maintained on every write: a page that stores
    /// many small entries must not pay a full scan per write, which is itself
    /// the work the quota exists to bound.
    used: usize,
}

/// Origin-keyed storage, owned by the browser process.
#[derive(Debug)]
pub struct StorageManager {
    partitions: BTreeMap<String, Partition>,
    used: usize,
    origin_limit: usize,
    total_limit: usize,
    /// When set, OPFS files are written through under
    /// `<root>/<origin-fingerprint>/`.
    disk_root: Option<PathBuf>,
}

impl Default for StorageManager {
    fn default() -> Self {
        StorageManager::new()
    }
}

impl StorageManager {
    /// A manager with the browser's default budgets, in memory only.
    pub fn new() -> Self {
        StorageManager::with_limits(MAX_ORIGIN_BYTES, MAX_TOTAL_BYTES)
    }

    /// A manager with explicit budgets. Tests use small ones; a host may set
    /// its own policy without a rebuild.
    pub fn with_limits(origin_limit: usize, total_limit: usize) -> Self {
        StorageManager {
            partitions: BTreeMap::new(),
            used: 0,
            origin_limit,
            total_limit,
            disk_root: None,
        }
    }

    /// A manager whose OPFS files persist in `root`, loaded from what is there.
    ///
    /// The root is the host's choice (a directory under `SF_HOME`). Each
    /// origin's directory is its key percent-encoded, which is reversible and
    /// one-to-one: unlike a hash, two origins can never land in one directory.
    /// No host string becomes a path segment, so nothing can walk out of the
    /// root. An entry that fails to read is reported, never skipped silently: a
    /// file that vanished would otherwise look like a page's bug.
    pub fn open_in(root: impl Into<PathBuf>) -> Result<StorageManager, StorageError> {
        let root = root.into();
        let mut manager = StorageManager::new();
        manager.disk_root = Some(root.clone());
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(manager),
            Err(e) => return Err(StorageError::Io(e.to_string())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| StorageError::Io(e.to_string()))?;
            let kind = entry.file_type().map_err(|e| StorageError::Io(e.to_string()))?;
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(key) = decode_key(&name) else {
                continue;
            };
            let mut partition = Partition::default();
            load_tree(&entry.path(), "", &mut partition)?;
            partition.used = partition.files.values().map(|b| b.len()).sum();
            manager.used += partition.used;
            manager.partitions.insert(key, partition);
        }
        Ok(manager)
    }

    /// The per-origin budget this manager enforces. `estimate()` reports this
    /// number, so a page sees the limit that actually refuses its write.
    pub fn origin_limit(&self) -> usize {
        self.origin_limit
    }

    /// Bytes all origins may store, across every partition.
    pub fn total_limit(&self) -> usize {
        self.total_limit
    }

    /// Bytes this origin has stored.
    pub fn used_bytes(&self, origin: &Origin) -> usize {
        self.partition(origin).map(|p| p.used).unwrap_or(0)
    }

    /// Bytes all origins have stored.
    pub fn total_bytes(&self) -> usize {
        self.used
    }

    /// Create a cache if it does not exist. Opening an existing one keeps its
    /// entries, as `caches.open()` does.
    pub fn open(&mut self, origin: &Origin, name: &str) -> Result<(), StorageError> {
        let partition = self.partition_mut(origin)?;
        partition.caches.entry(name.to_string()).or_default();
        Ok(())
    }

    /// Store `response` for `request` in the cache `name`.
    pub fn put(
        &mut self,
        origin: &Origin,
        name: &str,
        request: CacheKey,
        response: StoredResponse,
    ) -> Result<(), StorageError> {
        let key = partition_key(origin)?;
        let new_bytes = response.bytes();
        let total_before = self.used;
        let origin_limit = self.origin_limit;
        let total_limit = self.total_limit;
        let partition = self
            .partitions
            .entry(key)
            .or_insert_with(Partition::default);
        let Some(cache) = partition.caches.get_mut(name) else {
            return Err(StorageError::NoSuchCache(name.to_string()));
        };
        let freed = cache
            .entries
            .get(&request)
            .map(|old| old.bytes())
            .unwrap_or(0);
        let after = partition.used - freed + new_bytes;
        if after > origin_limit {
            return Err(StorageError::QuotaExceeded {
                used: partition.used,
                limit: origin_limit,
            });
        }
        let total_after = total_before - freed + new_bytes;
        if total_after > total_limit {
            return Err(StorageError::QuotaExceeded {
                used: total_before,
                limit: total_limit,
            });
        }
        cache.entries.insert(request, response);
        partition.used = after;
        self.used = total_after;
        Ok(())
    }

    /// The stored response for `request`, if the cache holds one.
    pub fn get(&self, origin: &Origin, name: &str, request: &CacheKey) -> Option<&StoredResponse> {
        self.partition(origin)?
            .caches
            .get(name)?
            .entries
            .get(request)
    }

    /// Remove one entry. `Ok(false)` means the cache held nothing for it.
    pub fn delete(
        &mut self,
        origin: &Origin,
        name: &str,
        request: &CacheKey,
    ) -> Result<bool, StorageError> {
        let key = partition_key(origin)?;
        let Some(partition) = self.partitions.get_mut(&key) else {
            return Ok(false);
        };
        let Some(cache) = partition.caches.get_mut(name) else {
            return Ok(false);
        };
        let Some(removed) = cache.entries.remove(request) else {
            return Ok(false);
        };
        let bytes = removed.bytes();
        partition.used -= bytes;
        self.used -= bytes;
        Ok(true)
    }

    /// Remove a whole cache. `Ok(false)` means there was no such cache.
    pub fn delete_cache(&mut self, origin: &Origin, name: &str) -> Result<bool, StorageError> {
        let key = partition_key(origin)?;
        let Some(partition) = self.partitions.get_mut(&key) else {
            return Ok(false);
        };
        let Some(cache) = partition.caches.remove(name) else {
            return Ok(false);
        };
        let bytes: usize = cache
            .entries
            .values()
            .map(StoredResponse::bytes)
            .sum();
        partition.used -= bytes;
        self.used -= bytes;
        Ok(true)
    }

    /// The cache names this origin opened, in a stable order.
    pub fn cache_names(&self, origin: &Origin) -> Vec<String> {
        self.partition(origin)
            .map(|p| p.caches.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The keys a cache holds, so a service worker can answer `cache.keys()`.
    pub fn keys(&self, origin: &Origin, name: &str) -> Result<Vec<CacheKey>, StorageError> {
        let cache = self
            .partition(origin)
            .and_then(|p| p.caches.get(name))
            .ok_or_else(|| StorageError::NoSuchCache(name.to_string()))?;
        Ok(cache.entries.keys().cloned().collect())
    }

    /// Write an OPFS file, creating any missing directory on disk.
    ///
    /// The write is all-or-nothing: a refused path or a full quota leaves both
    /// the memory image and the disk as they were.
    pub fn write_file(
        &mut self,
        origin: &Origin,
        path: &str,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<(), StorageError> {
        let path = checked_path(path)?;
        let bytes = bytes.into();
        let key = partition_key(origin)?;
        let new_bytes = bytes.len();
        let disk_root = self.disk_root.clone();
        let origin_limit = self.origin_limit;
        let total_limit = self.total_limit;
        let freed = self
            .partitions
            .get(&key)
            .and_then(|p| p.files.get(&path))
            .map_or(0, |old| old.len());
        let used_before = self.partitions.get(&key).map_or(0, |p| p.used);
        let after = used_before - freed + new_bytes;
        if after > origin_limit {
            return Err(StorageError::QuotaExceeded {
                used: used_before,
                limit: origin_limit,
            });
        }
        let total_after = self.used - freed + new_bytes;
        if total_after > total_limit {
            return Err(StorageError::QuotaExceeded {
                used: self.used,
                limit: total_limit,
            });
        }
        if let Some(root) = disk_root {
            let dir = origin_dir(&root, &key)?;
            let target = dir.join(&path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
            }
            std::fs::write(&target, &bytes).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        let partition = self.partitions.entry(key).or_default();
        partition.files.insert(path, bytes);
        partition.used = after;
        self.used = total_after;
        Ok(())
    }

    /// Read an OPFS file. `None` means the origin has no such file.
    pub fn read_file(&self, origin: &Origin, path: &str) -> Option<&[u8]> {
        let path = checked_path(path).ok()?;
        self.partition(origin)?
            .files
            .get(&path)
            .map(|b| b.as_slice())
    }

    /// Remove an OPFS file. `Ok(false)` means the origin had no such file.
    pub fn delete_file(&mut self, origin: &Origin, path: &str) -> Result<bool, StorageError> {
        let path = checked_path(path)?;
        let key = partition_key(origin)?;
        let disk_root = self.disk_root.clone();
        let Some(partition) = self.partitions.get_mut(&key) else {
            return Ok(false);
        };
        let Some(bytes) = partition.files.remove(&path) else {
            return Ok(false);
        };
        partition.used -= bytes.len();
        self.used -= bytes.len();
        if let Some(root) = disk_root {
            let target = origin_dir(&root, &key)?.join(&path);
            match std::fs::remove_file(&target) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(StorageError::Io(e.to_string())),
            }
        }
        Ok(true)
    }

    /// The file names directly inside `directory` (no sub-directory recursion),
    /// in a stable order.
    pub fn list(&self, origin: &Origin, directory: &str) -> Vec<String> {
        let dir = directory.trim_start_matches('/').trim_end_matches('/');
        let Some(partition) = self.partition(origin) else {
            return Vec::new();
        };
        partition
            .files
            .keys()
            .filter_map(|path| {
                let rest = if dir.is_empty() {
                    path.as_str()
                } else {
                    path.strip_prefix(dir)?.strip_prefix('/')?
                };
                if rest.is_empty() || rest.contains('/') {
                    None
                } else {
                    Some(rest.to_string())
                }
            })
            .collect()
    }

    // ---- IndexedDB -----------------------------------------------------
    //
    // A database is a version plus records grouped by `<database>/<store>`.
    // The binding owns the encoding of keys and values; this side owns the
    // partition, the quota and the rule that a refusal changes nothing.

    /// The version the origin's database `name` was opened at. 0 means the
    /// database does not exist, which is what `onupgradeneeded` reports as
    /// `oldVersion`.
    pub fn idb_version(&self, origin: &Origin, database: &str) -> u64 {
        self.partition(origin)
            .and_then(|p| p.versions.get(database).copied())
            .unwrap_or(0)
    }

    /// Record a database version. A version costs no quota: it is metadata of a
    /// few bytes, and charging it would make an empty database fill a budget.
    pub fn idb_set_version(
        &mut self,
        origin: &Origin,
        database: &str,
        version: u64,
    ) -> Result<(), StorageError> {
        let partition = self.partition_mut(origin)?;
        partition.versions.insert(database.to_string(), version);
        Ok(())
    }

    /// Store one record. `add_only` refuses a key that already exists
    /// (`Ok(false)`) instead of replacing it, which is what `add` promises.
    ///
    /// The bytes are the key and the value together; a replacement frees the
    /// bytes of the record it replaces before the quota is checked, so editing a
    /// record in place never needs room for both copies.
    pub fn idb_put(
        &mut self,
        origin: &Origin,
        database: &str,
        store: &str,
        key: &str,
        value: Vec<u8>,
        add_only: bool,
    ) -> Result<bool, StorageError> {
        let origin_key = partition_key(origin)?;
        let slot = record_slot(database, store);
        let new_bytes = key.len() + value.len();
        let origin_limit = self.origin_limit;
        let total_limit = self.total_limit;
        let total_before = self.used;
        let partition = self.partitions.entry(origin_key).or_default();
        let existing = partition
            .records
            .get(&slot)
            .and_then(|records| records.get(key));
        if add_only && existing.is_some() {
            return Ok(false);
        }
        let freed = existing.map(|old| old.len() + key.len()).unwrap_or(0);
        let after = partition.used + new_bytes - freed;
        if after > origin_limit {
            return Err(StorageError::QuotaExceeded {
                used: partition.used,
                limit: origin_limit,
            });
        }
        let total_after = total_before + new_bytes - freed;
        if total_after > total_limit {
            return Err(StorageError::QuotaExceeded {
                used: total_before,
                limit: total_limit,
            });
        }
        partition
            .records
            .entry(slot)
            .or_default()
            .insert(key.to_string(), value);
        partition.used = after;
        self.used = total_after;
        Ok(true)
    }

    /// One record's bytes, or `None`.
    pub fn idb_get(
        &self,
        origin: &Origin,
        database: &str,
        store: &str,
        key: &str,
    ) -> Option<&[u8]> {
        self.partition(origin)?
            .records
            .get(&record_slot(database, store))?
            .get(key)
            .map(|v| v.as_slice())
    }

    /// Every record of one store, in encoded-key order — which is the order a
    /// cursor and `getAll` walk.
    pub fn idb_entries(
        &self,
        origin: &Origin,
        database: &str,
        store: &str,
    ) -> Vec<(String, Vec<u8>)> {
        self.partition(origin)
            .and_then(|p| p.records.get(&record_slot(database, store)))
            .map(|records| {
                records
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Remove one record. `false` means the store held nothing for that key.
    pub fn idb_delete(
        &mut self,
        origin: &Origin,
        database: &str,
        store: &str,
        key: &str,
    ) -> bool {
        let Ok(origin_key) = partition_key(origin) else {
            return false;
        };
        let slot = record_slot(database, store);
        let Some(partition) = self.partitions.get_mut(&origin_key) else {
            return false;
        };
        let Some(records) = partition.records.get_mut(&slot) else {
            return false;
        };
        let Some(value) = records.remove(key) else {
            return false;
        };
        let bytes = value.len() + key.len();
        partition.used -= bytes;
        self.used -= bytes;
        true
    }

    /// Remove every record of one store. Answers how many were removed.
    pub fn idb_clear(&mut self, origin: &Origin, database: &str, store: &str) -> usize {
        let Ok(origin_key) = partition_key(origin) else {
            return 0;
        };
        let slot = record_slot(database, store);
        let Some(partition) = self.partitions.get_mut(&origin_key) else {
            return 0;
        };
        let Some(records) = partition.records.remove(&slot) else {
            return 0;
        };
        let bytes: usize = records
            .iter()
            .map(|(key, value)| key.len() + value.len())
            .sum();
        let removed = records.len();
        partition.used -= bytes;
        self.used -= bytes;
        removed
    }

    /// Remove a whole database: its version and every store's records.
    /// `false` means the origin never created it.
    pub fn idb_delete_database(&mut self, origin: &Origin, database: &str) -> bool {
        let Ok(origin_key) = partition_key(origin) else {
            return false;
        };
        let Some(partition) = self.partitions.get_mut(&origin_key) else {
            return false;
        };
        let mut existed = partition.versions.remove(database).is_some();
        let prefix = format!("{database}/");
        let slots: Vec<String> = partition
            .records
            .keys()
            .filter(|slot| slot.starts_with(&prefix))
            .cloned()
            .collect();
        for slot in slots {
            let Some(records) = partition.records.remove(&slot) else {
                continue;
            };
            existed = true;
            let bytes: usize = records
                .iter()
                .map(|(key, value)| key.len() + value.len())
                .sum();
            partition.used -= bytes;
            self.used -= bytes;
        }
        existed
    }

    /// The databases this origin created, in name order.
    pub fn idb_database_names(&self, origin: &Origin) -> Vec<String> {
        self.partition(origin)
            .map(|p| p.versions.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Forget everything one origin stored, including its disk files. This is
    /// the "site data" clear a host offers; it is never called implicitly.
    pub fn clear_origin(&mut self, origin: &Origin) {
        let Ok(key) = partition_key(origin) else {
            return;
        };
        if let Some(partition) = self.partitions.remove(&key) {
            self.used -= partition.used;
        }
        if let Some(root) = &self.disk_root {
            let _ = std::fs::remove_dir_all(root.join(encode_key(&key)));
        }
    }

    fn partition(&self, origin: &Origin) -> Option<&Partition> {
        if origin.is_opaque() {
            return None;
        }
        self.partitions.get(&origin.key())
    }

    fn partition_mut(&mut self, origin: &Origin) -> Result<&mut Partition, StorageError> {
        let key = partition_key(origin)?;
        Ok(self.partitions.entry(key).or_default())
    }
}

/// The record slot of one object store: `<database>/<store>`.
///
/// A database name with a `/` in it is legal and stays distinct from a store
/// of another database, because `idb_delete_database` removes by the
/// `<database>/` prefix of the same string it built.
fn record_slot(database: &str, store: &str) -> String {
    format!("{database}/{store}")
}

/// The partition key for an origin: an opaque origin has none.
fn partition_key(origin: &Origin) -> Result<String, StorageError> {
    if origin.is_opaque() {
        return Err(StorageError::OpaqueOrigin);
    }
    Ok(origin.key())
}

/// A path inside one origin's file tree, normalized to no leading slash.
///
/// `.` and `..` are refused rather than resolved: resolving would make
/// `a/../../b` legal, and the whole point of the check is that a path cannot
/// leave the tree it was given.
fn checked_path(path: &str) -> Result<String, StorageError> {
    if path.is_empty() || path.chars().any(|c| c.is_control() || c == '\\') {
        return Err(StorageError::InvalidPath(path.to_string()));
    }
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return Err(StorageError::InvalidPath(path.to_string()));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(StorageError::InvalidPath(path.to_string()));
        }
    }
    Ok(trimmed.to_string())
}

/// The origin key as a directory name: every byte outside `[A-Za-z0-9._-]` is
/// percent-encoded. Reversible, so an origin can be found again after a
/// restart, and one-to-one, so two origin keys never share a directory (a hash
/// could collide and hand one origin another's files).
fn encode_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for byte in key.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The origin key a directory name encodes, or `None` for a name this module
/// did not write.
fn decode_key(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            let hex = name.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-') {
            // Only the characters the encoder emits: a directory a host made
            // some other way is not one of this module's origins.
            out.push(byte);
            i += 1;
        } else {
            return None;
        }
    }
    String::from_utf8(out).ok()
}

/// The disk directory of one origin, created on first use.
fn origin_dir(root: &Path, key: &str) -> Result<PathBuf, StorageError> {
    let dir = root.join(encode_key(key));
    std::fs::create_dir_all(&dir).map_err(|e| StorageError::Io(e.to_string()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_key_encodes_to_a_reversible_directory_name() {
        for key in [
            "https://app.test",
            "https://app.test:8443",
            "http://a-b_c.example",
            "opaque:data:1",
        ] {
            let encoded = encode_key(key);
            assert!(
                encoded
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'%')),
                "{encoded} is not filesystem-safe"
            );
            assert_eq!(decode_key(&encoded).as_deref(), Some(key));
        }
        // Two keys that differ only by a character the encoder must escape stay
        // two directories: no origin can read another's files.
        assert_ne!(encode_key("https://a.test"), encode_key("https://a.test:80"));
        assert_eq!(decode_key("not-ours?"), None);
    }

    #[test]
    fn a_path_inside_an_origin_is_normalized_but_never_resolved_upwards() {
        assert_eq!(checked_path("/notes/a.txt").unwrap(), "notes/a.txt");
        assert_eq!(checked_path("notes/a.txt").unwrap(), "notes/a.txt");
        for bad in ["..", ".", "a/../b", "a/./b", "/a/", "a//b", ""] {
            assert!(checked_path(bad).is_err(), "{bad} must be refused");
        }
    }
}

/// Load every file under `dir` into a partition, keyed by its relative path.
fn load_tree(dir: &Path, prefix: &str, partition: &mut Partition) -> Result<(), StorageError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // A root that names an origin whose directory is gone has nothing to
        // load; that is not an error a page can act on.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(StorageError::Io(e.to_string())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| StorageError::Io(e.to_string()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type().map_err(|e| StorageError::Io(e.to_string()))?;
        if kind.is_dir() {
            load_tree(&entry.path(), &path, partition)?;
        } else {
            let bytes = std::fs::read(entry.path()).map_err(|e| StorageError::Io(e.to_string()))?;
            partition.files.insert(path, bytes);
        }
    }
    Ok(())
}
