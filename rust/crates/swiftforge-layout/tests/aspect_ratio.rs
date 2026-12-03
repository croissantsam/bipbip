#![cfg(target_os = "macos")]
//! `aspect-ratio` fills in the dimension that was not authored: width from height
//! and height from width, losing to an authored size but honouring the min/max
//! bounds.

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
fn a_width_and_a_ratio_give_the_height() {
    let root = layout("<div style='width: 160px; aspect-ratio: 16 / 9'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 160.0);
    assert_eq!(block.rect.height, 90.0, "160 / (16/9) = 90");
}

#[test]
fn a_height_and_a_ratio_give_the_width() {
    let root = layout("<div style='height: 90px; aspect-ratio: 16 / 9'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 160.0, "90 × (16/9) = 160");
    assert_eq!(block.rect.height, 90.0, "the authored height is untouched");
}

#[test]
fn a_bare_number_is_the_ratio() {
    let root = layout("<div style='width: 200px; aspect-ratio: 2'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.height, 100.0, "a 2:1 box is half as tall as it is wide");
}

#[test]
fn an_authored_height_beats_the_ratio() {
    let root = layout("<div style='width: 100px; height: 40px; aspect-ratio: 16 / 9'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.height, 40.0, "the authored height wins");
}

#[test]
fn min_height_still_beats_the_ratio() {
    let root = layout(
        "<div style='width: 100px; aspect-ratio: 16 / 9; min-height: 80px'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(
        block.rect.height, 80.0,
        "the ratio's 56.25 is raised to the 80px floor"
    );
}

#[test]
fn a_flex_item_keeps_its_ratio() {
    let root = layout(
        "<div style='display: flex; width: 300px'>\
         <div style='width: 80px; aspect-ratio: 1'></div>\
         <div style='width: 40px; height: 10px'></div></div>",
    );
    let flex = kind_of(&root, BoxKind::Flex).expect("the flex container");
    assert_eq!(flex.children[0].rect.width, 80.0);
    assert_eq!(flex.children[0].rect.height, 80.0, "a square stays square");
}

#[test]
fn without_a_ratio_nothing_changes() {
    let root = layout("<div style='width: 120px'>x</div>");
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 120.0);
    assert!(
        block.rect.height > 0.0 && block.rect.height < 40.0,
        "a line of text, not a derived height: {}",
        block.rect.height
    );
}

#[test]
fn border_box_keeps_the_border_box_at_the_ratio() {
    // With border-box the ratio applies to the border box, so a 200px square with
    // 10px of padding has a 180px content box and stays 200 x 200 painted.
    let root = layout(
        "<div style='box-sizing: border-box; width: 200px; padding: 10px; \
         aspect-ratio: 1'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 180.0, "the content box loses the padding");
    assert_eq!(block.rect.height, 180.0, "and stays square");
    let bb = block.border_rect();
    assert_eq!(bb.width, 200.0);
    assert_eq!(bb.height, 200.0, "the border box is the authored 200px");
}
