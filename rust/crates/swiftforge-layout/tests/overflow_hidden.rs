#![cfg(target_os = "macos")]
//! `overflow: hidden` is a paint-time clip: the box's children keep their layout
//! and only their paint is confined to the padding box.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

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

fn parent_of<'a>(b: &'a LayoutBox, node: u32) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.node.0 == node) {
        return Some(b);
    }
    b.children.iter().find_map(|child| parent_of(child, node))
}

#[test]
fn overflow_hidden_is_recorded() {
    let root = layout("<div style='overflow: hidden'>x</div>");
    assert_eq!(block_of(&root, "x").expect("the block").overflow, 1);
}

#[test]
fn overflow_clip_also_clips() {
    let root = layout("<div style='overflow: clip'>x</div>");
    assert_eq!(block_of(&root, "x").expect("the block").overflow, 1);
}

#[test]
fn overflow_visible_is_the_default() {
    let root = layout("<div style='overflow: visible'>x</div>");
    assert_eq!(block_of(&root, "x").expect("the block").overflow, 0);
    let root = layout("<div>x</div>");
    assert_eq!(block_of(&root, "x").expect("the block").overflow, 0);
}

#[test]
fn overflow_hidden_does_not_move_or_shrink_anything() {
    // A 200px tall child in a 50px tall box keeps its own rect: the clip is not a
    // layout constraint, so nothing is truncated or re-flowed.
    let root = layout(
        "<div style='overflow: hidden; height: 50px; width: 100px'>\
         <div style='width: 300px; height: 200px'>big</div></div>",
    );
    let inner = block_of(&root, "big").expect("the inner block");
    let outer = parent_of(&root, inner.node.0).expect("the container");
    assert_eq!(outer.rect.height, 50.0, "the container keeps its authored height");
    assert_eq!(inner.rect.width, 300.0, "the child is not narrowed");
    assert_eq!(inner.rect.height, 200.0, "and not shortened");
}

#[test]
fn the_padding_box_is_the_content_box_plus_the_padding() {
    // What `overflow: hidden` clips to: the border box inset by the border.
    let root = layout(
        "<div style='overflow: hidden; width: 100px; height: 40px; padding: 10px; \
         border: 5px solid #000'>\
         <div style='width: 300px; height: 200px'>big</div></div>",
    );
    let inner = block_of(&root, "big").expect("the inner block");
    let block = parent_of(&root, inner.node.0).expect("the container");
    let pb = block.padding_rect();
    assert_eq!(pb.width, 120.0, "100 of content plus 20 of padding");
    assert_eq!(pb.height, 60.0, "40 of content plus 20 of padding");
    assert_eq!(pb.x, block.rect.x - 10.0, "it starts at the padding edge");
    assert_eq!(pb.y, block.rect.y - 10.0);

    let bb = block.border_rect();
    assert_eq!(bb.width, 130.0, "the border box adds the 10 of border");
}
