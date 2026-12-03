#![cfg(target_os = "macos")]
//! The clip each paint op carries: `overflow: hidden` clips descendants to the
//! padding box, nested clips intersect, and a box is never clipped by its own
//! overflow.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, Paint};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn list(html: &str) -> (LayoutBox, swiftforge_display::DisplayList) {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    let list = build_display_list(&root);
    (root, list)
}

fn find<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| find(child, text))
}

fn parent_of<'a>(b: &'a LayoutBox, node: u32) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.node.0 == node) {
        return Some(b);
    }
    b.children.iter().find_map(|child| parent_of(child, node))
}

/// The clip of the fill painted for `node`.
fn clip_of(list: &swiftforge_display::DisplayList, node: u32) -> Option<swiftforge_display::Rect> {
    for item in &list.items {
        if item.node == node && matches!(item.paint, Paint::FillRect { .. }) {
            return item.clip;
        }
    }
    panic!("no fill for node {node}");
}

#[test]
fn a_child_of_a_hidden_box_is_clipped_to_its_padding_box() {
    let (root, list) = list(
        "<div style='overflow: hidden; width: 100px; height: 50px'>\
         <div style='width: 300px; height: 200px; background: #ff0000'>big</div></div>",
    );
    let inner = find(&root, "big").expect("the inner block");
    let outer = parent_of(&root, inner.node.0).expect("the container");
    let clip = clip_of(&list, inner.node.0).expect("the child is clipped");
    let pb = outer.padding_rect();
    assert_eq!(clip.x, pb.x);
    assert_eq!(clip.y, pb.y);
    assert_eq!(clip.width, 100.0, "clipped to the box's width");
    assert_eq!(clip.height, 50.0, "and its height");
}

#[test]
fn a_visible_box_clips_nothing() {
    let (root, list) = list(
        "<div style='width: 100px; height: 50px'>\
         <div style='width: 300px; height: 200px; background: #ff0000'>big</div></div>",
    );
    let inner = find(&root, "big").expect("the inner block");
    assert!(clip_of(&list, inner.node.0).is_none());
}

#[test]
fn a_box_is_not_clipped_by_its_own_overflow() {
    // Its background paints to its border box, outside the clip it imposes.
    let (root, list) = list(
        "<div style='overflow: hidden; width: 100px; height: 50px; background: #00ff00'>x</div>",
    );
    let block = find(&root, "x").expect("the block");
    assert!(
        clip_of(&list, block.node.0).is_none(),
        "the box's own background is not clipped by its own overflow"
    );
}

#[test]
fn nested_clips_intersect() {
    let (root, list) = list(
        "<div style='overflow: hidden; width: 100px; height: 50px'>\
         <div style='overflow: hidden; width: 300px; height: 300px'>\
         <div style='width: 400px; height: 400px; background: #0000ff'>deep</div>\
         </div></div>",
    );
    let deep = find(&root, "deep").expect("the deepest block");
    let clip = clip_of(&list, deep.node.0).expect("clipped");
    // The outer 100x50 box wins over the inner 300x300 one.
    assert_eq!(clip.width, 100.0);
    assert_eq!(clip.height, 50.0);
}

#[test]
fn text_inside_a_hidden_box_carries_the_same_clip() {
    let (_root, list) = list(
        "<div style='overflow: hidden; width: 80px; height: 20px'>\
         MMMMMMMMMMMMMMMM</div>",
    );
    let mut seen = 0;
    for item in &list.items {
        if let Paint::TextRun { .. } = item.paint {
            seen += 1;
            let clip = item.clip.expect("the text run is clipped");
            assert_eq!(clip.width, 80.0, "clipped to the box's width");
            assert_eq!(clip.height, 20.0);
        }
    }
    assert!(seen > 0, "a text run was emitted");
}
