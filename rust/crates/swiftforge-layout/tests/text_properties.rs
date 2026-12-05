#![cfg(target_os = "macos")]
//! Text-flow properties: `letter-spacing`, `word-spacing`, `white-space` and
//! `overflow-wrap`/`word-break`.
//!
//! The platform shaper's absolute advances are not part of this contract, so
//! every test asserts a *difference* (tracking adds exactly its own length per
//! gap) or a structural fact (a line count, a line width bounded by the box).

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str, css: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn text_box(b: &LayoutBox) -> &LayoutBox {
    if !b.lines.is_empty() {
        return b;
    }
    b.children
        .iter()
        .find_map(|child| {
            if child.lines.is_empty() && child.children.is_empty() {
                None
            } else {
                Some(text_box(child))
            }
        })
        .expect("a box with laid out lines")
}

fn line_width(html: &str, css: &str) -> f32 {
    text_box(&layout(html, css)).lines[0].width
}

fn line_count(html: &str, css: &str) -> usize {
    text_box(&layout(html, css)).lines.len()
}

const WORD: &str = "<p class='t'>abcd</p>";

#[test]
fn letter_spacing_adds_its_length_after_every_character() {
    let base = line_width(WORD, ".t { margin: 0; }");
    let spaced = line_width(WORD, ".t { margin: 0; letter-spacing: 2px; }");
    // Tracking follows each of the four characters, the last included, so two
    // pixels of tracking add eight.
    assert!(
        (spaced - base - 8.0).abs() < 0.01,
        "letter-spacing: 2px over four characters must add 8px: {base} -> {spaced}"
    );
}

#[test]
fn letter_spacing_is_inherited_into_a_span() {
    let html = "<p class='t'>a <span>bb</span> c</p>";
    let base = line_width(html, ".t { margin: 0; }");
    let spaced = line_width(html, ".t { margin: 0; letter-spacing: 3px; }");
    // The text is six characters in three runs ("a ", "bb", " c"); tracking
    // must add up across the run boundaries rather than be lost at each one.
    assert!(
        (spaced - base - 18.0).abs() < 0.02,
        "6 characters × 3px must add 18px: {base} -> {spaced}"
    );
}

#[test]
fn letter_spacing_wraps_a_line_that_no_longer_fits() {
    let html = "<p class='t'>hello there</p>";
    let natural = line_width(html, ".t { margin: 0; }");
    // A box two pixels wider than the untracked line holds it on one line…
    let width = natural + 2.0;
    let untracked = layout(html, &format!(".t {{ margin: 0; width: {width}px; }}"));
    assert_eq!(text_box(&untracked).lines.len(), 1);
    // …and the same text with tracking no longer does.
    let tracked = layout(
        html,
        &format!(".t {{ margin: 0; width: {width}px; letter-spacing: 4px; }}"),
    );
    assert!(
        text_box(&tracked).lines.len() >= 2,
        "tracking must push the line past the box"
    );
}

#[test]
fn word_spacing_adds_its_length_at_every_gap() {
    let html = "<p class='t'>a b c</p>";
    let base = line_width(html, ".t { margin: 0; }");
    let spaced = line_width(html, ".t { margin: 0; word-spacing: 10px; }");
    // Two spaces, ten pixels each.
    assert!(
        (spaced - base - 20.0).abs() < 0.01,
        "word-spacing: 10px over two spaces must add 20px: {base} -> {spaced}"
    );
}

#[test]
fn white_space_nowrap_never_wraps() {
    let html = "<p class='t'>one two three four five</p>";
    let normal = line_count(html, ".t { margin: 0; width: 60px; }");
    assert!(normal > 1, "the text must wrap by default: {normal} lines");
    let nowrap = line_count(html, ".t { margin: 0; width: 60px; white-space: nowrap; }");
    assert_eq!(nowrap, 1, "nowrap must keep one line");
}

#[test]
fn white_space_pre_keeps_newlines_and_never_wraps() {
    let html = "<p class='t'>a  b\nc</p>";
    let normal = line_count(html, ".t { margin: 0; }");
    assert_eq!(normal, 1, "a newline is whitespace when it collapses");
    let pre = layout(html, ".t { margin: 0; white-space: pre; }");
    let b = text_box(&pre);
    assert_eq!(b.lines.len(), 2, "the newline starts a second line");
    assert_eq!(b.text.get(b.lines[0].start..b.lines[0].end), Some("a  b"));
    assert_eq!(b.text.get(b.lines[1].start..b.lines[1].end), Some("c"));

    // Even a long line stays one line under `pre`.
    let long = line_count(
        "<p class='t'>one two three four five</p>",
        ".t { margin: 0; width: 60px; white-space: pre; }",
    );
    assert_eq!(long, 1);
}

#[test]
fn white_space_pre_preserves_a_run_of_spaces() {
    let one = line_width("<p class='t'>a b</p>", ".t { margin: 0; white-space: pre; }");
    let two = line_width("<p class='t'>a  b</p>", ".t { margin: 0; white-space: pre; }");
    assert!(
        two > one + 1.0,
        "the second space must take room under `pre`: {one} vs {two}"
    );
}

#[test]
fn white_space_pre_wrap_keeps_newlines_and_still_wraps() {
    let html = "<p class='t'>aaaa bbbb\ncccc</p>";
    let pre = line_count(html, ".t { margin: 0; width: 50px; white-space: pre; }");
    assert_eq!(pre, 2, "pre never wraps: one line per paragraph");
    let pre_wrap = line_count(
        html,
        ".t { margin: 0; width: 50px; white-space: pre-wrap; }",
    );
    assert!(
        pre_wrap > 2,
        "pre-wrap wraps the first paragraph too: {pre_wrap} lines"
    );
}

#[test]
fn white_space_pre_line_keeps_newlines_and_wraps() {
    let html = "<p class='t'>aaaa bbbb\ncccc</p>";
    // A newline is a hard break even when the box has room for everything.
    assert_eq!(
        line_count(html, ".t { margin: 0; white-space: pre-line; }"),
        2
    );
    assert_eq!(line_count(html, ".t { margin: 0; }"), 1);
    // It still wraps: in a 50px box the text needs more than the two lines the
    // newline alone asks for.
    let narrow = line_count(
        html,
        ".t { margin: 0; width: 50px; white-space: pre-line; }",
    );
    assert!(narrow > 2, "pre-line wraps as well: {narrow} lines");
}

#[test]
fn overflow_wrap_break_word_cuts_a_word_at_the_line_edge() {
    let html = "<p class='t'>abcdefghijklmnop</p>";
    let plain = layout(html, ".t { margin: 0; width: 50px; }");
    let plain_box = text_box(&plain);
    assert_eq!(plain_box.lines.len(), 1, "a word does not break by default");
    assert!(
        plain_box.lines[0].width > 50.0,
        "it overflows instead: {}",
        plain_box.lines[0].width
    );

    let broken = layout(html, ".t { margin: 0; width: 50px; overflow-wrap: break-word; }");
    let broken_box = text_box(&broken);
    assert!(
        broken_box.lines.len() > 1,
        "break-word must split the word: {} lines",
        broken_box.lines.len()
    );
    for line in &broken_box.lines {
        assert!(
            line.width <= 50.01,
            "every line stays inside the box: {}",
            line.width
        );
    }
    // The lines together still cover the whole word, in order.
    let mut at = 0;
    for line in &broken_box.lines {
        assert_eq!(line.start, at);
        at = line.end;
    }
    assert_eq!(at, broken_box.text.len());
}

#[test]
fn word_break_break_all_breaks_inside_a_word() {
    let html = "<p class='t'>abcdefghijklmnop</p>";
    let broken = layout(html, ".t { margin: 0; width: 50px; word-break: break-all; }");
    assert!(text_box(&broken).lines.len() > 1);
}

#[test]
fn the_word_wrap_alias_breaks_like_overflow_wrap() {
    let html = "<p class='t'>abcdefghijklmnop</p>";
    let broken = layout(html, ".t { margin: 0; width: 50px; word-wrap: break-word; }");
    assert!(text_box(&broken).lines.len() > 1);
}
