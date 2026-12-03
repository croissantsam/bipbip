#![cfg(target_os = "macos")]
//! `min-height` and `max-height` bound a box's used height, whatever produced it:
//! an authored height, the content, a flex line's stretch, or a table.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn find<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.text.trim() == text {
        return Some(b);
    }
    b.children.iter().find_map(|child| find(child, text))
}

fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

/// Every box in the tree, so a test can pick one by its geometry.
fn every_box<'a>(b: &'a LayoutBox, out: &mut Vec<&'a LayoutBox>) {
    out.push(b);
    for child in &b.children {
        every_box(child, out);
    }
}

fn with_height(root: &LayoutBox, height: f32) -> Option<&LayoutBox> {
    let mut boxes = Vec::new();
    every_box(root, &mut boxes);
    boxes
        .into_iter()
        .find(|b| (b.rect.height - height).abs() < 0.5)
}

#[test]
fn min_height_grows_an_authored_height() {
    let root = layout("<div style='height: 20px; min-height: 50px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.height, 50.0, "20px is below the 50px floor");
}

#[test]
fn min_height_grows_an_empty_box() {
    let root = layout("<div style='min-height: 40px'></div><div style='height: 10px'></div>");
    let boxed = with_height(&root, 40.0).expect("the box grown by min-height");
    assert_eq!(boxed.rect.height, 40.0, "an empty box still gets its floor");
    assert!(
        with_height(&root, 10.0).is_some(),
        "and the sibling below keeps its own height"
    );
}

#[test]
fn max_height_caps_an_authored_height() {
    let root = layout("<div style='height: 100px; max-height: 60px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.height, 60.0, "100px is above the 60px ceiling");
}

#[test]
fn max_height_caps_the_content() {
    let root = layout("<div style='max-height: 10px'>one line of text</div>");
    let block = block_of(&root, "one line of text").expect("the block with text");
    assert!(
        (block.rect.height - 10.0).abs() < 0.5,
        "the box is capped even though its text needs a line box: {}",
        block.rect.height
    );
}

#[test]
fn max_height_wins_over_an_authored_height_but_loses_to_min_height() {
    let capped = layout("<div style='height: 100px; max-height: 40px; min-height: 70px'>x</div>");
    let block = block_of(&capped, "x").expect("the block");
    assert_eq!(
        block.rect.height, 70.0,
        "when the floor is above the ceiling, min-height wins"
    );
}

#[test]
fn a_min_height_still_pushes_what_follows_down() {
    let root = layout(
        "<div style='min-height: 50px'>x</div><div style='height: 10px; background: red'></div>",
    );
    let block = block_of(&root, "x").expect("the block");
    let after = with_height(&root, 10.0).expect("the box after it");
    assert!(
        after.rect.y >= block.rect.y + 50.0 - 0.5,
        "the next box starts below the grown box: {} vs {}",
        after.rect.y,
        block.rect.y + 50.0
    );
}

#[test]
fn a_stretched_flex_item_respects_its_max_height() {
    let root = layout(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 100px'></div>\
         <div style='width: 60px; max-height: 40px'></div></div>",
    );
    fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
        if b.kind == BoxKind::Flex {
            return Some(b);
        }
        b.children.iter().find_map(flex_of)
    }
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children[1].rect.height, 40.0, "stretched up to its cap");
    assert_eq!(flex.children[0].rect.height, 100.0, "the tall one is untouched");
}

#[test]
fn a_min_height_flex_item_grows_past_its_line() {
    let root = layout(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; min-height: 70px'></div></div>",
    );
    fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
        if b.kind == BoxKind::Flex {
            return Some(b);
        }
        b.children.iter().find_map(flex_of)
    }
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[1].rect.height, 70.0,
        "the floor beats the 40px line's stretch"
    );
    assert!(
        (flex.rect.height - 70.0).abs() < 0.5,
        "and the line grows with it: {}",
        flex.rect.height
    );
}

#[test]
fn a_table_respects_min_height() {
    let root = layout("<table style='min-height: 90px'><tr><td>x</td></tr></table>");
    fn table_of(b: &LayoutBox) -> Option<&LayoutBox> {
        if b.kind == BoxKind::Table {
            return Some(b);
        }
        b.children.iter().find_map(table_of)
    }
    let table = table_of(&root).expect("the table");
    assert!(
        (table.rect.height - 90.0).abs() < 0.5,
        "the table is at least 90px tall: {}",
        table.rect.height
    );
}
