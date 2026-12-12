//! Which files in a WPT checkout are reftests, and what each one compares.
//!
//! The check reads the document's own `<link rel>` elements, the way the WPT
//! reftest document defines them: `rel="match"` means the picture must match
//! the `href`, `rel="mismatch"` means it must differ. A file with neither link
//! is not a reftest, and the harness says so instead of counting it as a pass.

use std::path::{Path, PathBuf};

/// What one link asks the harness to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Match,
    Mismatch,
}

/// One `rel="match"` or `rel="mismatch"` link of a reftest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub kind: Kind,
    /// The `href` as the document wrote it. The engine resolves it against the
    /// test's URL, exactly as it would on the web.
    pub href: String,
}

/// Every reftest link in the document, in document order.
pub fn links(html: &str) -> Vec<Link> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(offset) = lower[at..].find("<link") {
        let start = at + offset;
        let after = start + "<link".len();
        let closes = lower[after..].starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/');
        let Some(end) = tag_end(&lower, after) else {
            break;
        };
        if closes {
            if let Some(link) = link_at(&html[after..end]) {
                out.push(link);
            }
        }
        at = end + 1;
    }
    out
}

/// The index of the `>` that closes a tag, skipping a quoted attribute value.
fn tag_end(lower: &str, from: usize) -> Option<usize> {
    let bytes = lower.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (None, b'"') | (None, b'\'') => quote = Some(bytes[i]),
            (Some(open), byte) if byte == open => quote = None,
            (None, b'>') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The link a single `<link …>` tag declares, when it declares a reftest one.
fn link_at(tag: &str) -> Option<Link> {
    let attrs = attributes(tag);
    let rel = attrs.iter().find(|(name, _)| name == "rel")?.1.to_ascii_lowercase();
    let tokens: Vec<&str> = rel.split_ascii_whitespace().collect();
    let kind = if tokens.contains(&"mismatch") {
        Kind::Mismatch
    } else if tokens.contains(&"match") {
        Kind::Match
    } else {
        return None;
    };
    let href = attrs.iter().find(|(name, _)| name == "href")?.1.clone();
    if href.is_empty() {
        return None;
    }
    Some(Link { kind, href })
}

/// A tag's attributes, names lowercased, values as written.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let bytes = tag.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = tag[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                value = tag[start..i].to_string();
                i += 1;
            } else {
                let start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = tag[start..i].to_string();
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

/// Every `.html` file of a subset, sorted, relative to `root`.
///
/// A support directory holds the reference documents and helper files, not
/// tests, so it is left out; so are hidden directories.
pub fn find_tests(root: &Path, subset: &str) -> Vec<String> {
    let mut out = Vec::new();
    walk(&root.join(subset), root, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if matches!(name.as_str(), "support" | "resources" | "tools") {
                continue;
            }
            walk(&path, root, out);
        } else if kind.is_file() && name.ends_with(".html") {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

/// The file a test path names, when it stays inside `root`.
///
/// A path relative to `root` and an absolute path inside it are both accepted,
/// because a person running one test by hand types the second one.
pub fn inside(root: &Path, relative: &str) -> Option<PathBuf> {
    let given = Path::new(relative);
    if given.is_absolute() {
        return given.starts_with(root).then(|| given.to_path_buf());
    }
    if relative.split('/').any(|part| part == "..") {
        return None;
    }
    let path = root.join(relative);
    path.starts_with(root).then_some(path)
}
