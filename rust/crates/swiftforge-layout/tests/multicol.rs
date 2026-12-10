#![cfg(target_os = "macos")]
//! Multi-column fragmentation at the layout stage: a one-paragraph box becomes
//! N column boxes of near-equal height, and no word is painted twice.
//!
//! Why: `column-count` must not be a paint trick. The columns are the paragraph's
//! own lines, cut at line boundaries and re-based to their column, so the second
//! column starts exactly where the first stopped. The page test
//! (`swiftforge-page/tests/multicol.rs`) proves the painted frame; this one pins
//! the geometry and the text split.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

const WORDS: &str = "the quick brown fox jumps over the lazy dog and then it runs away into the \
                     wide green field while the sun sets slowly behind the hills and the wind \
                     turns cold ";

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn text_boxes(b: &LayoutBox, out: &mut Vec<LayoutBox>) {
    if b.kind == BoxKind::Text {
        out.push(b.clone());
        return;
    }
    for child in &b.children {
        text_boxes(child, out);
    }
}

fn columns(html: &str) -> Vec<LayoutBox> {
    let root = layout(html);
    let mut out = Vec::new();
    text_boxes(&root, &mut out);
    out
}

#[test]
fn a_paragraph_becomes_two_columns_of_near_equal_height() {
    let html = format!(
        "<div style='column-count:2; width:200px; font-size:10px; line-height:12px'>{WORDS}{WORDS}{WORDS}</div>"
    );
    let columns = columns(&html);
    assert_eq!(columns.len(), 2, "the paragraph paints as two columns");
    let (left, right) = (&columns[0], &columns[1]);
    assert_eq!(left.rect.y, right.rect.y, "both columns start on the first line");
    assert!(
        right.rect.x > left.rect.x + left.rect.width,
        "the second column sits to the right of the first, past the 1em gap: {} then {}",
        left.rect.x,
        right.rect.x
    );
    let difference = (left.rect.height - right.rect.height).abs();
    assert!(
        difference <= 12.0,
        "the columns are balanced within a line: {} against {}",
        left.rect.height,
        right.rect.height
    );
    assert_eq!(
        left.rect.width, right.rect.width,
        "the columns are the same width"
    );
}

#[test]
fn the_second_column_continues_the_text_the_first_column_stopped_at() {
    let html = format!(
        "<div style='column-count:2; width:200px; font-size:10px; line-height:12px'>{WORDS}</div>"
    );
    let columns = columns(&html);
    assert_eq!(columns.len(), 2);
    let first = columns[0].text.trim_end().to_string();
    let second = columns[1].text.trim_start().to_string();
    assert!(!first.is_empty() && !second.is_empty(), "both columns carry text");
    // The two halves are the paragraph, in order, with nothing dropped or
    // repeated: the first ends on a word boundary, and the second starts with
    // the word after it.
    let (head, tail) = WORDS.trim().split_at(first.len());
    assert_eq!(
        first,
        head.trim_end(),
        "the first column is the paragraph's prefix"
    );
    assert_eq!(
        second.trim_end(),
        tail.trim_start(),
        "the second column starts where the first stopped"
    );
}

#[test]
fn a_column_width_chooses_the_count_the_box_has_room_for() {
    let html = format!(
        "<div style='column-width:90px; column-gap:16px; width:200px; font-size:10px; line-height:12px'>{WORDS}{WORDS}</div>"
    );
    let columns = columns(&html);
    assert_eq!(
        columns.len(),
        2,
        "200 px holds two 90 px columns and one 16 px gap, not three"
    );
}

#[test]
fn one_column_and_a_box_with_block_children_are_left_alone() {
    let single = format!("<div style='column-count:1; width:200px'>{WORDS}{WORDS}</div>");
    assert_eq!(columns(&single).len(), 1, "`column-count: 1` is one column");

    // Block children are not fragmented: the brief's test is a paragraph, and
    // pretending to fragment blocks would be a second layout model.
    let blocks = "<div style='column-count:2; width:200px'>\
                  <div style='height:40px'>a</div><div style='height:40px'>b</div></div>";
    let root = layout(blocks);
    let mut found = Vec::new();
    text_boxes(&root, &mut found);
    assert!(
        found.iter().all(|b| b.rect.x == found[0].rect.x),
        "block content stays in one column"
    );
}
