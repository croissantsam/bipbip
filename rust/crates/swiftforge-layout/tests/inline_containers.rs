//! `display: inline-flex`, `inline-grid` and `inline-table`.
//!
//! The builder routes these to the flex, grid and table code. This file pins
//! that routing down: the box kind and the placement the container produces.
#![cfg(target_os = "macos")]

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str, css: &str) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    (doc, root)
}

fn find<'a>(b: &'a LayoutBox, tag: &str, doc: &Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    b.children.iter().find_map(|c| find(c, tag, doc))
}

#[test]
fn an_inline_flex_container_places_its_children_in_a_row() {
    let (doc, root) = layout(
        "<div><span class='f'><i class='a'>a</i><i class='b'>b</i></span></div>",
        ".f{display:inline-flex}.a,.b{display:block;width:20px;height:10px;margin:0}",
    );
    let container = find(&root, "span", &doc).expect("the inline-flex container");
    assert_eq!(container.kind, BoxKind::Flex);
    assert_eq!(container.children.len(), 2);
    let (first, second) = (&container.children[0], &container.children[1]);
    assert!(
        (second.rect.x - (first.rect.x + 20.0)).abs() < 1.0,
        "the second item sits one 20px item to the right: {} then {}",
        first.rect.x,
        second.rect.x
    );
}

#[test]
fn an_inline_grid_container_places_its_children_in_tracks() {
    let (doc, root) = layout(
        "<div><span class='g'><i class='a'>a</i><i class='b'>b</i></span></div>",
        ".g{display:inline-grid;grid-template-columns:40px 40px}\
         .a,.b{display:block;height:10px;margin:0}",
    );
    let container = find(&root, "span", &doc).expect("the inline-grid container");
    assert_eq!(container.kind, BoxKind::Grid);
    assert_eq!(container.children.len(), 2);
    let (first, second) = (&container.children[0], &container.children[1]);
    assert!(
        (second.rect.x - (first.rect.x + 40.0)).abs() < 1.0,
        "the second item starts in the next 40px track: {} then {}",
        first.rect.x,
        second.rect.x
    );
}

#[test]
fn an_inline_table_goes_through_the_table_layout() {
    let (doc, root) = layout(
        "<div><table class='t'><tr><td>a</td><td>b</td></tr></table></div>",
        ".t{display:inline-table}td{margin:0;padding:0}",
    );
    let table = find(&root, "table", &doc).expect("the inline-table");
    assert_eq!(table.kind, BoxKind::Table);
    assert!(table.rect.width > 0.0, "the table gets a width");
}
