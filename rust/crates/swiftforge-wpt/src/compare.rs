//! The pixel comparison between a reftest and its reference.
//!
//! The default is an exact match, which is what a reftest means. A test may
//! allow a little difference in its own `<meta name="fuzzy">` (antialiasing at
//! an edge, for example), and only that declared tolerance is applied — the
//! harness never widens it to make a picture pass.

/// One painted frame: RGBA, row-major, 8 bits per channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// How much a test lets its picture differ from the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuzz {
    /// The largest per-channel difference a pixel may have and still count as
    /// the same pixel.
    pub max_difference: u8,
    /// How many pixels may still differ with an exact match.
    pub total_pixels: u32,
}

impl Fuzz {
    /// An exact match: what a reftest means when it declares nothing.
    pub const NONE: Fuzz = Fuzz {
        max_difference: 0,
        total_pixels: 0,
    };
}

/// What the comparison found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diff {
    /// Pixels whose largest channel difference is over the tolerance.
    pub differing: usize,
    /// The largest channel difference of any pixel.
    pub max_channel: u8,
    /// The first pixel that differs, as `(x, y)`.
    pub first: Option<(usize, usize)>,
}

/// Compare two frames of the same size, allowing `tolerance` per channel.
///
/// A pixel counts as differing only when one of its channels is more than
/// `tolerance` away from the reference: that is how a reftest's own fuzzy
/// range is read.
pub fn compare(expected: &Frame, actual: &Frame, tolerance: u8) -> Diff {
    let mut diff = Diff {
        differing: 0,
        max_channel: 0,
        first: None,
    };
    let pixels = (expected.width * expected.height).min(actual.width * actual.height);
    if expected.width != actual.width || expected.height != actual.height {
        // A different canvas is a different picture; the caller reports it.
        diff.differing = usize::MAX;
        return diff;
    }
    for index in 0..pixels {
        let at = index * 4;
        let channel = (0..4)
            .map(|offset| {
                let a = expected.pixels[at + offset];
                let b = actual.pixels[at + offset];
                a.abs_diff(b)
            })
            .max()
            .unwrap_or(0);
        diff.max_channel = diff.max_channel.max(channel);
        if channel > tolerance {
            diff.differing += 1;
            if diff.first.is_none() {
                diff.first = Some((index % expected.width, index / expected.width));
            }
        }
    }
    diff
}

/// Whether a picture matches, under the tolerance the test declared.
pub fn matches(diff: &Diff, fuzz: Fuzz) -> bool {
    (diff.differing as u32) <= fuzz.total_pixels
}

/// The tolerance a document declares in `<meta name="fuzzy">`.
///
/// The format is `maxDifference=0-5;totalPixels=0-100`; a bare number means
/// that number, and a range means its upper end. A document without the meta
/// allows no difference.
pub fn fuzz_from_meta(html: &str) -> Fuzz {
    let lower = html.to_ascii_lowercase();
    let mut fuzz = Fuzz::NONE;
    let mut at = 0;
    while let Some(offset) = lower[at..].find("<meta") {
        let start = at + offset;
        let after = start + "<meta".len();
        let Some(end) = lower[after..].find('>') else {
            break;
        };
        let tag = &html[after..after + end];
        let (name, content) = meta_fields(tag);
        if name.eq_ignore_ascii_case("fuzzy") {
            for pair in content.split(';') {
                let Some((key, value)) = pair.split_once('=') else {
                    continue;
                };
                let high = value
                    .split('-')
                    .next_back()
                    .unwrap_or("0")
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(0);
                if key.trim().eq_ignore_ascii_case("maxDifference") {
                    fuzz.max_difference = high.min(u8::MAX as u32) as u8;
                } else if key.trim().eq_ignore_ascii_case("totalPixels") {
                    fuzz.total_pixels = high;
                }
            }
        }
        at = after + end + 1;
    }
    fuzz
}

/// The `name` and `content` of a `<meta …>` tag.
fn meta_fields(tag: &str) -> (String, String) {
    let mut name = String::new();
    let mut content = String::new();
    let mut rest = tag;
    while !rest.is_empty() {
        let key_end = rest.find('=').unwrap_or(rest.len());
        let key = rest[..key_end].trim().trim_end_matches('/').trim().to_ascii_lowercase();
        let key = key.rsplit_once(char::is_whitespace).map(|(_, last)| last.to_string()).unwrap_or(key);
        if key_end == rest.len() {
            break;
        }
        let mut value = rest[key_end + 1..].trim_start();
        let (text, tail) = if let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let inner = &value[quote.len_utf8()..];
            match inner.find(quote) {
                Some(close) => (inner[..close].to_string(), &inner[close + 1..]),
                None => (inner.to_string(), ""),
            }
        } else {
            let stop = value.find(char::is_whitespace).unwrap_or(value.len());
            (value[..stop].to_string(), &value[stop..])
        };
        match key.as_str() {
            "name" => name = text,
            "content" => content = text,
            _ => {}
        }
        value = tail;
        rest = value;
    }
    (name, content)
}
