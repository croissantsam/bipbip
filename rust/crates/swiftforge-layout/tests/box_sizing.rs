#![cfg(target_os = "macos")]
//! `box-sizing: border-box` measures `width`/`height` from the border box, so the
//! box's own padding and border come out of the authored size instead of adding
//! to it.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("body { margin: 0 }");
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

/// The border-box width of a laid-out box.
fn border_box_width(b: &LayoutBox) -> f32 {
    b.rect.width + b.padding.horizontal() + b.border.horizontal()
}

#[test]
fn border_box_takes_the_edges_out_of_the_width() {
    let root = layout(
        "<div style='box-sizing: border-box; width: 100px; padding: 10px; \
         border: 5px solid #000'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 70.0, "100 − 20 padding − 10 border");
    assert!(
        (border_box_width(block) - 100.0).abs() < 0.5,
        "the border box is the authored 100px: {}",
        border_box_width(block)
    );
}

#[test]
fn content_box_is_still_the_default() {
    let root = layout(
        "<div style='width: 100px; padding: 10px; border: 5px solid #000'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 100.0, "the content is the authored 100px");
    assert!(
        (border_box_width(block) - 130.0).abs() < 0.5,
        "and the border box adds the edges: {}",
        border_box_width(block)
    );
}

#[test]
fn border_box_takes_the_edges_out_of_the_height() {
    let root = layout(
        "<div style='box-sizing: border-box; height: 100px; padding: 10px; \
         border: 5px solid #000'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.height, 70.0, "100 − 20 padding − 10 border");
}

#[test]
fn border_box_applies_to_min_width() {
    let root = layout(
        "<div style='box-sizing: border-box; width: 50px; padding: 10px; \
         min-width: 120px'>x</div>",
    );
    let block = block_of(&root, "x").expect("the block");
    assert_eq!(block.rect.width, 100.0, "the floor includes the 20px of padding");
    assert!(
        (border_box_width(block) - 120.0).abs() < 0.5,
        "so the border box is the 120px floor: {}",
        border_box_width(block)
    );
}

#[test]
fn border_box_applies_to_a_flex_container() {
    let root = layout(
        "<div style='display: flex; box-sizing: border-box; width: 200px; \
         padding: 10px'>\
         <div style='width: 50px; height: 10px'></div></div>",
    );
    let flex = kind_of(&root, BoxKind::Flex).expect("the flex container");
    assert!(
        (flex.rect.width - 180.0).abs() < 0.5,
        "the container's content is 200 − 20: {}",
        flex.rect.width
    );
    assert!(
        (flex.rect.x - 10.0).abs() < 0.5,
        "its content origin sits after the 10px of left padding: {}",
        flex.rect.x
    );
    assert!(
        (flex.children[0].rect.x - flex.rect.x).abs() < 0.5,
        "and the item starts at that content origin: {} vs {}",
        flex.children[0].rect.x,
        flex.rect.x
    );
}

#[test]
fn border_box_applies_to_a_table_cell() {
    let root = layout(
        "<table><tr><td style='box-sizing: border-box; width: 100px; padding: 5px'>\
         x</td></tr></table>",
    );
    let table = kind_of(&root, BoxKind::Table).expect("the table");
    let cell = &table.children[0].children[0];
    assert_eq!(cell.rect.width, 90.0, "the content is 100 − 10 padding");
    assert!(
        (border_box_width(cell) - 100.0).abs() < 0.5,
        "and the cell's border box is the authored 100px: {}",
        border_box_width(cell)
    );
}
