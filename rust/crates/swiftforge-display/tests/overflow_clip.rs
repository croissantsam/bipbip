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
fn clip_of(list: &swiftforge_display::DisplayList, node: u32) -> Option<swiftforge_display::Clip> {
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
    assert_eq!(clip.rect.x, pb.x);
    assert_eq!(clip.rect.y, pb.y);
    assert_eq!(clip.rect.width, 100.0, "clipped to the box's width");
    assert_eq!(clip.rect.height, 50.0, "and its height");
    assert_eq!(clip.radius(), 0.0, "square corners by default");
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
    assert_eq!(clip.rect.width, 100.0);
    assert_eq!(clip.rect.height, 50.0);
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
            assert_eq!(clip.rect.width, 80.0, "clipped to the box's width");
            assert_eq!(clip.rect.height, 20.0);
        }
    }
    assert!(seen > 0, "a text run was emitted");
}

#[test]
fn a_rounded_box_clips_its_content_to_the_same_radius() {
    let (_, plain) = self::list(
        "<div style='overflow: hidden; border-radius: 12px; width: 100px; height: 50px; \
         background: #00ff00'></div>",
    );
    let clipped_own: Vec<_> = plain.items.iter().filter(|item| item.clip.is_some()).collect();
    assert!(clipped_own.is_empty(), "a box is not clipped by its own overflow");

    let (_root, list) = self::list(
        "<div style='overflow: hidden; border-radius: 12px; width: 100px; height: 50px'>\
         <div style='width: 300px; height: 300px; background: #00ff00'></div></div>",
    );
    let clip = list
        .items
        .iter()
        .find_map(|item| item.clip)
        .expect("the child is clipped");
    assert_eq!(clip.radius(), 12.0, "the box's border-radius is the clip's");
    assert_eq!(clip.rect.width, 100.0);
}

#[test]
fn a_rounded_clip_inside_a_square_one_keeps_its_corners() {
    let (_root, list) = list(
        "<div style='overflow: hidden; width: 100px; height: 50px'>\
         <div style='overflow: hidden; border-radius: 8px; width: 40px; height: 40px'>\
         <div style='width: 200px; height: 200px; background: #0000ff'></div></div></div>",
    );
    let clip = list
        .items
        .iter()
        .find_map(|item| item.clip)
        .filter(|clip| clip.rect.width == 40.0)
        .expect("the inner clip");
    assert_eq!(clip.radius(), 8.0, "the innermost radius survives the intersection");
}

#[test]
fn scrolling_moves_the_clip_with_the_paint() {
    let (root, mut list) = list(
        "<div style='overflow: hidden; width: 100px; height: 50px'>\
         <div style='width: 200px; height: 200px; background: #ff0000'>big</div></div>",
    );
    let inner = find(&root, "big").expect("the inner block");
    let before = clip_of(&list, inner.node.0).expect("clipped");
    let paint_before = list
        .items
        .iter()
        .find(|item| item.node == inner.node.0)
        .and_then(|item| match item.paint {
            Paint::FillRect { rect, .. } => Some(rect.y),
            _ => None,
        })
        .expect("the fill");
    list.translate_y(-100.0);
    let after = clip_of(&list, inner.node.0).expect("still clipped");
    let paint_after = list
        .items
        .iter()
        .find(|item| item.node == inner.node.0)
        .and_then(|item| match item.paint {
            Paint::FillRect { rect, .. } => Some(rect.y),
            _ => None,
        })
        .expect("the fill");
    assert_eq!(paint_after, paint_before - 100.0, "the paint moved up");
    assert_eq!(
        after.rect.y,
        before.rect.y - 100.0,
        "and the clip moved with it"
    );
}
