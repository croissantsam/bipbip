//! `display: inline-block` coverage.
//!
//! This engine has no inline-level block boxes: `inline-block` is built as a
//! block box (`tree/builder.rs`), so a run of them stacks instead of sitting on
//! a common baseline. The test pins that behaviour down rather than the CSS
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
fn inline_block_becomes_a_block_box() {
    let (doc, root) = layout(
        "<div class='p'><span class='i'>a</span></div>",
        ".p{width:200px}.i{display:inline-block;width:40px;height:20px}",
    );
    let span = find(&root, "span", &doc).expect("span");
    assert_eq!(span.kind, BoxKind::Block);
    assert!((span.rect.width - 40.0).abs() < 1.0, "width={}", span.rect.width);
    assert!((span.rect.height - 20.0).abs() < 1.0, "height={}", span.rect.height);
}

#[test]
fn two_inline_blocks_stack_instead_of_sharing_a_line() {
    let (doc, root) = layout(
        "<div class='p'><span class='i'>a</span><span class='i'>b</span></div>",
        ".p{width:200px}.i{display:inline-block;width:40px;height:20px}",
    );
    let p = find(&root, "div", &doc).expect("block container");
    assert_eq!(p.children.len(), 2);
    let (first, second) = (&p.children[0], &p.children[1]);
    assert_eq!(first.kind, BoxKind::Block);
    assert_eq!(second.kind, BoxKind::Block);
    assert!(
        (second.rect.y - (first.rect.y + 20.0)).abs() < 1.0,
        "second inline-block should start below the first: y={} then {}",
        first.rect.y,
        second.rect.y
    );
}
