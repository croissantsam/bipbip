//! A string in UTF-16 code units, which is how JavaScript counts it: `length`,
//! `charCodeAt`, `slice`, `codePointAt`, and the offsets the regex engine needs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// A string's `length`, in UTF-16 code units: a character outside the BMP (a
/// surrogate pair) is two units.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

thread_local! {
    /// Whether a string is pure ASCII, remembered per allocation.
    ///
    /// This is what keeps UTF-16 indexing and `length` O(1) on the strings that
    /// dominate a real page — bundles, CSV, HTML. Scanning a multi-kilobyte
    /// string per access turns an ordinary `charCodeAt(i++)` parse loop over a
    /// 150 kB file into O(n²): d3-dsv's tokenizer alone took ~48 s that way.
    /// The flag is a function of the content, which is immutable, so an entry
    /// never goes stale; a dead entry is pruned on insertion.
    static ASCII_STRINGS: RefCell<HashMap<usize, (Weak<str>, bool)>> =
        RefCell::new(HashMap::new());
}

/// Boundary for the ASCII cache: past it, dead entries are pruned.
const ASCII_CACHE_LIMIT: usize = 4096;

pub fn string_is_ascii(s: &Rc<str>) -> bool {
    let key = Rc::as_ptr(s) as *const () as usize;
    let cached = ASCII_STRINGS.with(|c| {
        let c = c.borrow();
        match c.get(&key) {
            // The upgraded `Rc` has to be *this* allocation: a freed string's
            // address can be reused by another one.
            Some((w, ascii)) => w.upgrade().filter(|rc| Rc::ptr_eq(rc, s)).map(|_| *ascii),
            None => None,
        }
    });
    if let Some(ascii) = cached {
        return ascii;
    }
    let ascii = s.is_ascii();
    ASCII_STRINGS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= ASCII_CACHE_LIMIT {
            c.retain(|_, (w, _)| w.strong_count() > 0);
        }
        c.insert(key, (Rc::downgrade(s), ascii));
    });
    ascii
}

/// `length` of a shared string: O(1) for the ASCII strings that dominate.
pub fn utf16_len_rc(s: &Rc<str>) -> usize {
    if string_is_ascii(s) {
        s.len()
    } else {
        utf16_len(s)
    }
}

/// The UTF-16 code unit at `index`, surrogate halves included, for a shared
/// string: an ASCII string is indexed by byte.
pub fn utf16_unit_at_rc(s: &Rc<str>, index: usize) -> Option<u16> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| *b as u16);
    }
    s.encode_utf16().nth(index)
}

/// The character that starts at UTF-16 unit `index`, for a shared string, with
/// the same `None`-inside-a-pair rule as [`utf16_char_at`].
pub fn utf16_char_at_rc(s: &Rc<str>, index: usize) -> Option<String> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| (*b as char).to_string());
    }
    utf16_char_at(s, index)
}

/// UTF-16 units `[from, to)` of a shared string, with the same clamping as
/// [`utf16_slice`]. An ASCII string is cut by byte, which is one slice instead
/// of a walk from the start of the string: a tokenizer slicing a 150 kB file per
/// field would otherwise be O(n²).
pub fn utf16_slice_rc(s: &Rc<str>, from: usize, to: usize) -> String {
    if string_is_ascii(s) {
        let from = from.min(s.len());
        let to = to.min(s.len()).max(from);
        return s[from..to].to_string();
    }
    utf16_slice(s, from, to)
}

/// `codePointAt` on a shared string: for ASCII the unit is the code point.
pub fn utf16_code_point_at_rc(s: &Rc<str>, index: usize) -> Option<u32> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| *b as u32);
    }
    utf16_code_point_at(s, index)
}

/// The character that starts at UTF-16 unit `index`.
///
/// JS would return a lone surrogate for the second half of a pair; a Rust
/// `String` cannot hold one, so a unit inside a pair has no character and
/// yields `None` (the pair's character is returned at its first unit).
pub fn utf16_char_at(s: &str, index: usize) -> Option<String> {
    let mut pos = 0;
    for ch in s.chars() {
        if pos == index {
            return Some(ch.to_string());
        }
        pos += ch.len_utf16();
        if pos > index {
            return None;
        }
    }
    None
}

/// The code point starting at unit `index`; at a low surrogate half its own
/// unit value, which is what `codePointAt` returns.
pub fn utf16_code_point_at(s: &str, index: usize) -> Option<u32> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let unit = *units.get(index)?;
    if (0xD800..0xDC00).contains(&unit) {
        if let Some(&low) = units.get(index + 1) {
            if (0xDC00..0xE000).contains(&low) {
                return Some(0x10000 + ((unit as u32 - 0xD800) << 10) + (low as u32 - 0xDC00));
            }
        }
    }
    Some(unit as u32)
}

/// UTF-16 units `[from, to)` of `s`, clamped outwards to character boundaries:
/// a cut inside a surrogate pair drops that character rather than yielding half
/// of it.
pub fn utf16_slice(s: &str, from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for ch in s.chars() {
        let (start, end) = (pos, pos + ch.len_utf16());
        pos = end;
        if end <= from {
            continue;
        }
        if start >= to {
            break;
        }
        if start < from || end > to {
            continue;
        }
        out.push(ch);
    }
    out
}

/// The UTF-16 offset of the character at `char_index`: the regex engine indexes
/// characters, JS reports code units.
pub fn utf16_offset(s: &str, char_index: usize) -> usize {
    s.chars().take(char_index).map(char::len_utf16).sum()
}

/// Characters `from..to` of `s`, clamped: the regex engine's own index space, so
/// every match span is turned into text through this.
pub fn chars_slice(s: &str, from: usize, to: usize) -> String {
    s.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// Character index holding a UTF-16 unit offset: `lastIndex` is in units, the
/// engine counts characters. An offset inside a surrogate pair rounds down to
/// the pair's start, and one past the end gives the character count.
pub fn char_index_of_utf16(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in s.chars().enumerate() {
        if seen + c.len_utf16() > units {
            return i;
        }
        seen += c.len_utf16();
    }
    s.chars().count()
}

/// The byte offset of the character containing UTF-16 unit `index` (the string's
/// length when the index is at or past its end).
pub fn utf16_to_byte(s: &str, index: usize) -> usize {
    let mut pos = 0;
    for (byte, ch) in s.char_indices() {
        if pos + ch.len_utf16() > index {
            return byte;
        }
        pos += ch.len_utf16();
    }
    s.len()
}
