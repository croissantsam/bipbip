#![cfg(target_os = "macos")]
//! `align-items: stretch` — the flex default — fills the line's cross axis: an
//! item shorter than its line grows to it, a taller one keeps its size, and the
//! other alignments leave it alone.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Flex {
        return Some(b);
    }
    b.children.iter().find_map(flex_of)
}

const TALL_AND_SHORT: &str = "<div style='width: 60px; height: 40px; background: #00f'></div>\
<div style='width: 60px; height: 20px; background: #0f0'></div>";

#[test]
fn the_short_item_grows_to_its_line() {
    let root = layout(&format!(
        "<div style='display: flex; width: 200px'>{TALL_AND_SHORT}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children.len(), 2);
    assert_eq!(flex.children[0].rect.height, 40.0, "the tall item keeps 40");
    assert_eq!(
        flex.children[1].rect.height, 40.0,
        "the 20px item stretches to the line"
    );
    assert!(
        (flex.children[1].rect.y - flex.children[0].rect.y).abs() < 0.5,
        "and both start at the same top: {} vs {}",
        flex.children[1].rect.y,
        flex.children[0].rect.y
    );
}

#[test]
fn flex_start_does_not_stretch() {
    let root = layout(&format!(
        "<div style='display: flex; align-items: flex-start; width: 200px'>{TALL_AND_SHORT}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[1].rect.height, 20.0,
        "with align-items: flex-start the short item keeps its height"
    );
    assert!(
        (flex.children[1].rect.y - flex.children[0].rect.y).abs() < 0.5,
        "and sits at the top"
    );
}

#[test]
fn center_keeps_the_height_and_moves_the_item() {
    let root = layout(&format!(
        "<div style='display: flex; align-items: center; width: 200px'>{TALL_AND_SHORT}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children[1].rect.height, 20.0, "not stretched");
    assert!(
        (flex.children[1].rect.y - (flex.children[0].rect.y + 10.0)).abs() < 0.5,
        "centred against the 40px line: {} vs {}",
        flex.children[1].rect.y,
        flex.children[0].rect.y
    );
}

#[test]
fn a_taller_item_is_not_shrunk() {
    let root = layout(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 70px'></div></div>",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[1].rect.height, 70.0,
        "an item taller than the rest keeps its height and makes the line"
    );
    assert_eq!(flex.children[0].rect.height, 70.0, "the short one stretches");
}

#[test]
fn each_wrapped_line_stretches_on_its_own() {
    // 200px wide: 60px items fit three per line. The first line is 40 tall, the
    // second holds a taller item and is 50 tall.
    let root = layout(
        "<div style='display: flex; flex-wrap: wrap; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 50px'></div>\
         <div style='width: 60px; height: 20px'></div></div>",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert!(
        flex.children[4].rect.y > flex.children[0].rect.y,
        "the last two items are on a second line"
    );
    assert_eq!(
        flex.children[4].rect.height, 50.0,
        "and stretch to that line's 50px, not the first line's 40"
    );
    assert_eq!(
        flex.children[3].rect.height, 50.0,
        "the tall item of the second line keeps its height"
    );
}

#[test]
fn a_stretched_item_paints_the_full_line() {
    // The stretching has to reach the box itself, not just its geometry: its own
    // children stay at the top, as in CSS.
    let root = layout(&format!(
        "<div style='display: flex; width: 200px'>{TALL_AND_SHORT}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    let short = &flex.children[1];
    assert_eq!(short.rect.height, 40.0);
    assert!(
        (flex.rect.height - 40.0).abs() < 0.5,
        "the container is one 40px line: {}",
        flex.rect.height
    );
}
