//! Find in page: every match of a query in the text the page actually paints,
//! with the rectangle each one occupies, and the wrap `Find Next` uses.
//!
//! The walk is over the frame's own text runs, not over the DOM: a run carries
//! the string it paints and its baseline, so a match is a place on the page, not
//! a string in a tree. A box layout dropped (`display: none`) paints no run and
//! is therefore not found, which is what a reader sees.
//!
//! Geometry comes from the same shaper layout measured with
//! (`swiftforge_text::PlatformShaper`), so a highlight starts and ends where the
//! glyphs do, and the letter and word spacing the run carries is added at the
//! same places layout added it.
//!
//! Two limits are stated rather than hidden: a run painted with a rotation
//! (`transform: rotate()`) is highlighted by its unrotated rectangle, and the
//! comparison is per character after a lowercase mapping, so a query whose
//! lowercase form is longer than itself matches only literally.

use std::fmt::Write as _;

use swiftforge_layout::Rect;
use swiftforge_text::{PlatformShaper, Shaper};

use swiftforge_page::InteractivePage;

/// One occurrence of the query in the painted text.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// The index of the text run it was found in (`InteractivePage::text_runs`).
    pub run: usize,
    /// Byte range inside that run's text; `text[start..end]` is the match as
    /// the page spells it, not as the query did.
    pub start: usize,
    pub end: usize,
    /// The match as the page spells it, not as the query did.
    pub text: String,
    /// The match's box, in the page's own coordinates: the top of the line to
    /// its baseline, from the first glyph's left edge to the last one's right.
    pub rect: Rect,
}

/// The matches of one query, and which of them is the current one.
#[derive(Debug, Clone, PartialEq)]
pub struct Find {
    query: String,
    matches: Vec<Match>,
    active: usize,
}

impl Find {
    /// Find `query` in `page`. An empty query has no matches, as in a browser.
    pub fn of(page: &InteractivePage, query: &str) -> Self {
        let matches = if query.is_empty() {
            Vec::new()
        } else {
            search(page, query)
        };
        Find {
            query: query.to_string(),
            matches,
            active: 0,
        }
    }

    /// The query this search was made for.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Every match, in paint order: top to bottom, then left to right.
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// How many matches there are.
    pub fn len(&self) -> usize {
        self.matches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// The current match, the one the shell highlights most strongly.
    pub fn active(&self) -> Option<&Match> {
        self.matches.get(self.active)
    }

    /// Which match is current.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Move to the next match and return it. After the last one the search
    /// starts again at the first, which is what `⌘G` does.
    pub fn next(&mut self) -> Option<&Match> {
        if self.matches.is_empty() {
            return None;
        }
        self.active = (self.active + 1) % self.matches.len();
        self.active()
    }

    /// The search as JSON, the shape the C ABI hands the shell:
    /// `{"query":…,"index":0,"matches":[{"rect":{…},"text":…}]}`.
    ///
    /// `index` is the current match, so a find bar highlights the search's own
    /// choice and not one it has to re-derive.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(48 + self.matches.len() * 96);
        out.push_str("{\"query\":");
        push_json_string(&mut out, &self.query);
        let _ = write!(out, ",\"index\":{},\"matches\":[", self.active);
        for (i, hit) in self.matches.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"rect\":{{\"x\":{:.2},\"y\":{:.2},\"width\":{:.2},\"height\":{:.2}}},\"text\":",
                hit.rect.x, hit.rect.y, hit.rect.width, hit.rect.height
            );
            push_json_string(&mut out, &hit.text);
            out.push('}');
        }
        out.push_str("]}");
        out
    }

    /// Move to the previous match, wrapping back to the last.
    pub fn previous(&mut self) -> Option<&Match> {
        if self.matches.is_empty() {
            return None;
        }
        self.active = if self.active == 0 {
            self.matches.len() - 1
        } else {
            self.active - 1
        };
        self.active()
    }
}

/// Append `text` as a JSON string, escaping what JSON requires and nothing
/// else: the shell reads it with `JSONSerialization`.
fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Whether `ch` lowercases to exactly `want`, one character for one.
fn folded_is(ch: char, want: char) -> bool {
    let mut folded = ch.to_lowercase();
    folded.next() == Some(want) && folded.next().is_none()
}

/// The matches in paint order.
fn search(page: &InteractivePage, query: &str) -> Vec<Match> {
    let shaper = PlatformShaper::default();
    let wanted: Vec<char> = query.to_lowercase().chars().collect();
    let mut out = Vec::new();

    for (index, run) in page.text_runs().iter().enumerate() {
        let chars: Vec<(usize, char)> = run.text.char_indices().collect();
        if chars.len() < wanted.len() || wanted.is_empty() {
            continue;
        }
        // One shape per run: the advance of a match is the sum of the advances
        // of its characters, exactly as layout measured them.
        let shaped = shaper.shape(&run.text, run.font_size, &run.font);
        // Where each character starts, and how wide it is with the spacing this
        // run carries (`letter-spacing` per character, `word-spacing` per gap).
        let mut left: Vec<f32> = Vec::with_capacity(chars.len());
        let mut widths: Vec<f32> = Vec::with_capacity(chars.len());
        let mut x = 0.0_f32;
        for (i, (_, ch)) in chars.iter().enumerate() {
            let advance = shaped.advances.get(i).copied().unwrap_or(0.0);
            left.push(x);
            widths.push(advance + run.letter_spacing);
            x += advance + run.letter_spacing;
            if ch.is_whitespace() {
                x += run.word_spacing;
            }
        }
        let top = run.baseline_y - shaped.ascent;
        let height = shaped.ascent + shaped.descent;

        let mut start = 0;
        while start + wanted.len() <= chars.len() {
            let hit = chars[start..]
                .iter()
                .zip(wanted.iter())
                .all(|((_, ch), want)| folded_is(*ch, *want));
            if !hit {
                start += 1;
                continue;
            }
            let end = start + wanted.len();
            let x0 = run.x + left[start];
            let x1 = run.x + left[end - 1] + widths[end - 1];
            let end_byte = chars[end - 1].0 + chars[end - 1].1.len_utf8();
            out.push(Match {
                run: index,
                start: chars[start].0,
                end: end_byte,
                text: run.text[chars[start].0..end_byte].to_string(),
                rect: Rect::new(x0, top, x1 - x0, height),
            });
            // Matches never overlap: the search resumes after this one.
            start = end;
        }
    }

    // Paint order is not strictly top-to-bottom for floats and positioned
    // boxes, so the list is sorted: a reader's `next` follows the page down.
    out.sort_by(|a, b| {
        (a.rect.y, a.rect.x)
            .partial_cmp(&(b.rect.y, b.rect.x))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}
