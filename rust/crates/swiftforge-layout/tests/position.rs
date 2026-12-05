//! Positioning and content-height coverage: `position: fixed` shares the
//! absolute path (out of flow, offsets from the containing block) and a block's
//! height follows its content.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn find<'a>(b: &'a LayoutBox, tag: &str, doc: &Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    for c in &b.children {
        if let Some(f) = find(c, tag, doc) {
            return Some(f);
        }
    }
    None
}

fn layout(html: &str, css: &str, width: f32) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, width);
    (doc, root)
}

#[test]
fn height_follows_the_content_of_a_block() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span><span class='b'>b</span></div>",
        ".p{width:100px}.p span{display:block;height:10px}",
        800.0,
    );
    let div = find(&root, "div", &doc).unwrap();
    assert!(
        (div.rect.height - 20.0).abs() < 0.5,
        "two 10px children should make a 20px block, got {}",
        div.rect.height
    );
}

#[test]
fn position_fixed_is_out_of_flow_like_absolute() {
    let (doc, root) = layout(
        "<div class='p'><span class='f'>f</span><span class='s'>s</span></div>",
        ".p{position:relative;width:200px;height:200px}\
         .f{position:fixed;top:10px;left:20px;width:20px;height:20px}\
         .s{width:20px;height:20px}",
        800.0,
    );
    let div = find(&root, "div", &doc).unwrap();
    let fixed = &div.children[0];
    let following = &div.children[1];

    // Offsets are applied from the containing block, as for `absolute`. This
    // engine does not anchor `fixed` to the viewport (see layout.md).
    assert!((fixed.rect.x - 20.0).abs() < 1.0, "fixed x={}", fixed.rect.x);
    assert!((fixed.rect.y - 10.0).abs() < 1.0, "fixed y={}", fixed.rect.y);

    // Out of flow: the following sibling starts at the container's top.
    assert!(
        (following.rect.y - 0.0).abs() < 1.0,
        "following sibling y={}",
        following.rect.y
    );
}

#[test]
fn right_and_bottom_place_an_absolute_box_from_the_far_edges() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{position:relative;width:200px;height:100px}\
         .a{position:absolute;right:20px;bottom:10px;width:30px;height:20px}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    // 200 - 20 - 30 and 100 - 10 - 20.
    assert!((a.rect.x - 150.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 70.0).abs() < 1.0, "y={}", a.rect.y);
}

#[test]
fn left_and_top_win_when_both_offsets_are_given() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{position:relative;width:200px;height:100px}\
         .a{position:absolute;left:10px;right:20px;top:5px;bottom:15px;width:30px;height:20px}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.x - 10.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 5.0).abs() < 1.0, "y={}", a.rect.y);
}
