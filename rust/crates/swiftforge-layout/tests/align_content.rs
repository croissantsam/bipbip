#![cfg(target_os = "macos")]
//! `align-content` on a wrapping flex container: where the lines sit inside a
//! container taller than they are (200px tall, two 40px lines, 120px free).

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

const ITEMS: &str = "<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>";

/// Top of each line, relative to the container's content box.
fn line_tops(align: &str) -> Vec<f32> {
    let html = format!(
        "<div style='display: flex; flex-wrap: wrap; align-content: {align}; \
         height: 200px; width: 200px'>{ITEMS}</div>"
    );
    let doc = parse(&html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
        if b.kind == BoxKind::Flex {
            return Some(b);
        }
        b.children.iter().find_map(flex_of)
    }
    let flex = flex_of(&root).expect("the flex container");
    let mut tops: Vec<f32> = Vec::new();
    for item in &flex.children {
        let top = item.rect.y - flex.rect.y;
        if !tops.iter().any(|t| (t - top).abs() < 0.5) {
            tops.push(top);
        }
    }
    tops
}

#[test]
fn flex_start_packs_the_lines_at_the_top() {
    assert_eq!(line_tops("flex-start"), vec![0.0, 40.0]);
}

#[test]
fn center_centres_the_lines() {
    // 120px free: 60 above the lines and 60 below.
    assert_eq!(line_tops("center"), vec![60.0, 100.0]);
}

#[test]
fn flex_end_pushes_the_lines_to_the_bottom() {
    assert_eq!(line_tops("flex-end"), vec![120.0, 160.0]);
}

#[test]
fn space_between_spreads_the_lines_apart() {
    // All the free space goes between the two lines.
    assert_eq!(line_tops("space-between"), vec![0.0, 160.0]);
}

#[test]
fn space_around_gives_each_line_an_equal_share_of_the_edges() {
    // 120 / 2 lines = 60 a line, split into 30 above, 30 below, plus 60 between.
    assert_eq!(line_tops("space-around"), vec![30.0, 130.0]);
}

#[test]
fn space_evenly_gives_the_edges_the_same_gap_as_the_middle() {
    // 120 / 3 gaps = 40 each: above, between, below.
    assert_eq!(line_tops("space-evenly"), vec![40.0, 120.0]);
}

#[test]
fn a_container_as_tall_as_its_lines_ignores_align_content() {
    // Without spare height the distribution has nothing to give.
    let html = format!(
        "<div style='display: flex; flex-wrap: wrap; align-content: space-between; \
         width: 200px'>{ITEMS}</div>"
    );
    let doc = parse(&html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
        if b.kind == BoxKind::Flex {
            return Some(b);
        }
        b.children.iter().find_map(flex_of)
    }
    let flex = flex_of(&root).expect("the flex container");
    assert!(
        (flex.rect.height - 80.0).abs() < 0.5,
        "the container is two 40px lines: {}",
        flex.rect.height
    );
    let tops: Vec<f32> = flex
        .children
        .iter()
        .map(|item| item.rect.y - flex.rect.y)
        .collect();
    assert!(
        tops.iter().all(|top| *top < 40.5),
        "the last line follows the first with no spread: {tops:?}"
    );
}
