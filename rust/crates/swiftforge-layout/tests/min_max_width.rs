#![cfg(target_os = "macos")]
//! `min-width` and `max-width` bound a box's used width: authored widths, flex
//! stretching, growing and shrinking, and tables.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

fn kind_of<'a>(b: &'a LayoutBox, kind: BoxKind) -> Option<&'a LayoutBox> {
    if b.kind == kind {
        return Some(b);
    }
    b.children.iter().find_map(|child| kind_of(child, kind))
}

#[test]
fn min_width_grows_an_authored_width() {
    let root = layout("<div style='width: 20px; min-width: 100px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 100.0, "20px is below the 100px floor");
}

#[test]
fn max_width_caps_an_authored_width() {
    let root = layout("<div style='width: 300px; max-width: 60px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 60.0, "300px is above the 60px ceiling");
}

#[test]
fn min_width_wins_over_a_lower_max_width() {
    let root = layout("<div style='min-width: 120px; max-width: 80px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 120.0, "when the floor is above the ceiling, min wins");
}

#[test]
fn a_column_flex_item_respects_its_max_width() {
    let root = layout(
        "<div style='display: flex; flex-direction: column; width: 200px'>\
         <div style='height: 10px'></div>\
         <div style='height: 10px; max-width: 50px'></div></div>",
    );
    let flex = kind_of(&root, BoxKind::Flex).expect("the flex container");
    assert_eq!(flex.children[0].rect.width, 200.0, "the first item is stretched");
    assert_eq!(
        flex.children[1].rect.width, 50.0,
        "the second stops at its max-width"
    );
}

#[test]
fn flex_shrink_stops_at_min_width() {
    // Two 80px items in a 100px row: each would shrink to 50, but the first has a
    // 70px floor.
    let root = layout(
        "<div style='display: flex; width: 100px'>\
         <div style='width: 80px; height: 10px; min-width: 70px'></div>\
         <div style='width: 80px; height: 10px'></div></div>",
    );
    let flex = kind_of(&root, BoxKind::Flex).expect("the flex container");
    assert_eq!(flex.children[0].rect.width, 70.0, "shrunk only to its floor");
    assert!(
        flex.children[1].rect.width < 70.0,
        "the other one took the rest of the shrink: {}",
        flex.children[1].rect.width
    );
}

#[test]
fn flex_grow_stops_at_max_width() {
    let root = layout(
        "<div style='display: flex; width: 200px'>\
         <div style='flex: 1; height: 10px; max-width: 60px'></div></div>",
    );
    let flex = kind_of(&root, BoxKind::Flex).expect("the flex container");
    assert_eq!(
        flex.children[0].rect.width, 60.0,
        "the item grew only up to its ceiling, leaving the rest free"
    );
}

#[test]
fn a_table_respects_min_width() {
    let root = layout("<table style='min-width: 150px'><tr><td>x</td></tr></table>");
    let table = kind_of(&root, BoxKind::Table).expect("the table");
    assert_eq!(table.rect.width, 150.0, "the table is at least 150px wide");
}
