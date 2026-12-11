//! Media Source Extensions: the bytes a page appends become an element's source.
//!
//! The page's surface (`MediaSource`, `SourceBuffer`, `URL.createObjectURL`)
//! lives in `swiftforge-webapi`; the bytes live here, because the element that
//! plays them is here. One source is a list of appends: each accepted
//! `appendBuffer` adds bytes and bumps a generation, and the element re-reads
//! the source when the generation moves.
//!
//! This slice reads one complete media segment per source — a whole MP4 or WebM
//! file in its first append — not fragmented ones: a `moof` segment names
//! samples through a box layout this crate does not read yet, and a second
//! append would concatenate a second file onto the first. Both are refused with
//! the reason, so a page never gets a silent empty source.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use swiftforge_media_codec::{mp4, webm};

/// The bytes one `MediaSource` holds.
pub struct SourceState {
    /// The MIME type its `SourceBuffer` named.
    pub mime: Option<String>,
    /// What the page appended, in order.
    pub bytes: Vec<u8>,
    /// Bumped by every accepted append: the element reloads on a new value.
    pub generation: u64,
    /// Whether the page called `endOfStream()`.
    pub ended: bool,
}

thread_local! {
    /// The sources this page created, keyed by the number its object URL names.
    static SOURCES: RefCell<HashMap<u64, SourceState>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// A new, empty source. Its number is what the object URL carries.
pub fn create() -> u64 {
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    SOURCES.with(|s| {
        s.borrow_mut().insert(
            id,
            SourceState {
                mime: None,
                bytes: Vec::new(),
                generation: 0,
                ended: false,
            },
        );
    });
    id
}

/// The `blob:` URL a page gets from `URL.createObjectURL(mediaSource)`.
pub fn object_url(id: u64) -> String {
    format!("blob:swiftforge/{id}")
}

/// The source an object URL names, when this page created it.
pub fn id_of(url: &str) -> Option<u64> {
    url.strip_prefix("blob:swiftforge/")?.parse().ok()
}

/// Record the MIME type the page asked for with `addSourceBuffer`.
pub fn set_mime(id: u64, mime: String) {
    SOURCES.with(|s| {
        if let Some(source) = s.borrow_mut().get_mut(&id) {
            source.mime = Some(mime);
        }
    });
}

/// Append one segment to `id`, bound to the buffer's MIME type.
///
/// The bytes must be a container this crate reads, and the first append must be
/// a whole file. A refusal says why; the page reports it on the buffer's
/// `error`, the way a browser reports a decode error.
pub fn append(id: u64, mime: &str, bytes: Vec<u8>) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("the append carries no bytes".to_string());
    }
    let kind = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let container = match kind.as_str() {
        "video/mp4" => mp4::is_mp4(&bytes),
        "video/webm" | "video/x-matroska" | "video/mkv" => webm::is_webm(&bytes),
        other => return Err(format!("{other} is not a media type this engine reads")),
    };
    if !container {
        return Err(format!("the appended bytes are not {kind}"));
    }
    SOURCES.with(|s| {
        let mut sources = s.borrow_mut();
        let Some(source) = sources.get_mut(&id) else {
            return Err("the MediaSource is gone".to_string());
        };
        if !source.bytes.is_empty() {
            return Err(
                "this engine reads one complete file per MediaSource; a second append is not read"
                    .to_string(),
            );
        }
        source.mime = Some(mime.to_string());
        source.bytes = bytes;
        source.generation += 1;
        Ok(())
    })
}

/// `endOfStream()`: no more appends are expected.
pub fn end(id: u64) {
    SOURCES.with(|s| {
        if let Some(source) = s.borrow_mut().get_mut(&id) {
            source.ended = true;
        }
    });
}

/// The generation and the byte length of the source an object URL names, with
/// no copy: every property read asks this, and the file can be large.
/// `None` when the page never created the URL, or revoked it.
pub fn state_of(url: &str) -> Option<(u64, usize)> {
    let id = id_of(url)?;
    SOURCES.with(|s| {
        let sources = s.borrow();
        let source = sources.get(&id)?;
        Some((source.generation, source.bytes.len()))
    })
}

/// The bytes an object URL holds. Copies the file, so only a real reload asks
/// this; `state_of` is the check that runs on every read.
pub fn bytes_for(url: &str) -> Option<Vec<u8>> {
    let id = id_of(url)?;
    SOURCES.with(|s| s.borrow().get(&id).map(|source| source.bytes.clone()))
}

/// `URL.revokeObjectURL(url)`: the source is gone, and so is its URL.
pub fn revoke(url: &str) -> bool {
    match id_of(url) {
        Some(id) => SOURCES.with(|s| s.borrow_mut().remove(&id).is_some()),
        None => false,
    }
}

/// `MediaSource.readyState`: `open` until `endOfStream()`, `closed` once the
/// source is revoked (which drops it from the registry).
pub fn ready_state(id: u64) -> &'static str {
    SOURCES.with(|s| match s.borrow().get(&id) {
        Some(source) if source.ended => "ended",
        Some(_) => "open",
        None => "closed",
    })
}
