//! `display: inline-flex` coverage.
//!
//! The engine has no inline-level flex containers: `inline-flex` reaches
//! `build_flex` (`tree/builder.rs`) exactly like `flex`, so the items lay out in
//! a row but the container itself is block-level — as wide as the line and
//! starting on its own line. These tests pin that down rather than the CSS
//! ideal, so the matrix can say exactly what is implemented.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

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

fn layout(html: &str, css: &str) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    (doc, root)
}

#[test]
fn inline_flex_lays_its_items_out_in_a_row() {
    let (doc, root) = layout(
        "<div><section class='f'><span class='i'>a</span><span class='i'>b</span></section></div>",
        ".f{display:inline-flex}.i{width:40px;height:20px}",
    );
    let f = find(&root, "section", &doc).expect("inline-flex container");
    assert_eq!(f.kind, BoxKind::Flex, "inline-flex builds a flex container");
    assert_eq!(f.children.len(), 2);
    let (first, second) = (&f.children[0], &f.children[1]);
    // Flex items are blockified, so neither child is inline-level any more.
    assert_eq!(first.kind, BoxKind::Block);
    assert_eq!(second.kind, BoxKind::Block);
    assert!(
        (first.rect.width - 40.0).abs() < 1.0,
        "the item keeps its 40px width: {}",
        first.rect.width
    );
    assert!(
        (second.rect.x - (first.rect.x + first.rect.width)).abs() < 1.0,
        "the second item sits beside the first, not below it: x={} after x={}+{}",
        second.rect.x,
        first.rect.x,
        first.rect.width
    );
    assert!(
        (second.rect.y - first.rect.y).abs() < 1.0,
        "both items share the container's row: y={} then {}",
        first.rect.y,
        second.rect.y
    );
}

#[test]
fn two_inline_flex_containers_stack_instead_of_sharing_a_line() {
    // The container is block-level, so it starts its own line and takes that
    // line's width: an inline-level box would shrink to its items and share the
    // line instead.
    let (doc, root) = layout(
        "<div class='p'>\
         <section class='f'><span class='i'>a</span></section>\
         <section class='f'><span class='i'>b</span></section>\
         </div>",
        ".p{width:200px}.f{display:inline-flex}.i{width:40px;height:20px}",
    );
    let p = find(&root, "div", &doc).expect("block container");
    assert_eq!(p.children.len(), 2);
    let (first, second) = (&p.children[0], &p.children[1]);
    assert_eq!(first.kind, BoxKind::Flex);
    assert_eq!(second.kind, BoxKind::Flex);
    assert!(
        (first.rect.width - 200.0).abs() < 1.0,
        "an inline-flex container is as wide as the line, not its items: {}",
        first.rect.width
    );
    assert!(
        (second.rect.y - (first.rect.y + first.rect.height)).abs() < 1.0,
        "the second container starts below the first: y={} then {} (height {})",
        first.rect.y,
        second.rect.y,
        first.rect.height
    );
}
