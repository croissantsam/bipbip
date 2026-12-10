//! Charset decoding for document and subresource bodies.
//!
//! The engine has no encoding library: the real web sends UTF-8 almost
//! everywhere, and the two legacy labels that remain (`windows-1252` and
//! `iso-8859-1`) differ from UTF-8 only in the high byte, so they are decoded
//! here from a table.
//!
//! `iso-8859-1` decodes as windows-1252, as the WHATWG encoding standard says
//! and as every browser does: the two encodings differ only in the C1 range,
//! and a site that labels a curly quote `iso-8859-1` meant the quote, not the
//! control character.
//!
//! An unknown label falls back to lossy UTF-8: a mislabelled byte then shows
//! as `�`, which a reader can see, instead of failing a whole document.

/// The `charset` parameter of a `Content-Type` value, normalised.
pub fn charset_from_content_type(content_type: &str) -> Option<String> {
    for param in content_type.split(';').skip(1) {
        let Some((name, value)) = param.split_once('=') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("charset") {
            continue;
        }
        let value = normalize(value);
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

/// A charset label reduced to the name this module matches on: no quotes, no
/// surrounding space, lowercased.
pub fn normalize(label: &str) -> String {
    label
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_ascii_lowercase()
}

/// Decode `body` as `label`, defaulting to UTF-8.
///
/// A byte-order mark wins over the label: a body that starts with one carries
/// its own encoding, and a server that forgot the header is more common than
/// one that contradicts the mark.
pub fn decode(body: &[u8], label: Option<&str>) -> String {
    if let Some(rest) = body.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = body.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = body.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    match label.map(normalize).as_deref() {
        Some(
            "windows-1252"
            | "cp1252"
            | "x-cp1252"
            | "iso-8859-1"
            | "iso8859-1"
            | "iso_8859-1"
            | "latin1"
            | "latin-1"
            | "us-ascii"
            | "ascii",
        ) => windows_1252(body),
        Some("utf-16le") => utf16(body, true),
        Some("utf-16be") => utf16(body, false),
        _ => String::from_utf8_lossy(body).into_owned(),
    }
}

fn utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn windows_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        match byte {
            0x00..=0x7F => out.push(byte as char),
            0x80..=0x9F => out.push(C1[(byte - 0x80) as usize]),
            _ => out.push(char::from_u32(byte as u32).unwrap_or('\u{FFFD}')),
        }
    }
    out
}

/// Bytes `0x80..=0x9F` in windows-1252. The five holes (`0x81`, `0x8D`, `0x8F`,
/// `0x90`, `0x9D`) are undefined there and keep their C1 code point, as the
/// encoding standard specifies.
const C1: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_1252_byte_decodes_to_its_accented_letter() {
        assert_eq!(decode(&[0x63, 0x61, 0x66, 0xE9], Some("windows-1252")), "café");
    }

    #[test]
    fn high_bytes_are_read_through_the_c1_table() {
        assert_eq!(decode(&[0x93, 0x71, 0x94, 0x80], Some("cp1252")), "“q”€");
    }

    #[test]
    fn a_bom_beats_a_wrong_label() {
        let body = b"\xEF\xBB\xBFcaf\xC3\xA9";
        assert_eq!(decode(body, Some("windows-1252")), "café");
    }

    #[test]
    fn the_charset_parameter_is_read_from_a_content_type() {
        assert_eq!(
            charset_from_content_type("text/html; charset=\"Windows-1252\""),
            Some("windows-1252".to_string())
        );
        assert_eq!(charset_from_content_type("text/html"), None);
    }
}
