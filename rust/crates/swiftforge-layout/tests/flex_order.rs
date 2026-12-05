#![cfg(target_os = "macos")]
//! `order` on flex items: the layout tree — and therefore the display list —
//! lists the items in ascending `order`, ties keeping their source order.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str, css: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn flex_box(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Flex {
        return Some(b);
    }
    b.children.iter().find_map(flex_box)
}

fn the_flex_box(b: &LayoutBox) -> &LayoutBox {
    flex_box(b).expect("a flex container")
}

#[test]
fn items_are_placed_in_ascending_order() {
    // Authored: a 20px item with order 2, then a 10px item with order 1.
    let root = layout(
        "<div class='row'><div class='a'></div><div class='b'></div></div>",
        ".row { display: flex; } .a { width: 20px; height: 10px; order: 2; } \
         .b { width: 10px; height: 10px; order: 1; }",
    );
    let row = the_flex_box(&root);
    assert_eq!(row.children.len(), 2);
    // The order:1 item comes first, at the container's left edge…
    assert!(
        (row.children[0].rect.width - 10.0).abs() < 0.01,
        "the order:1 item leads: {}",
        row.children[0].rect.width
    );
    assert!((row.children[0].rect.x - row.rect.x).abs() < 0.01);
    // …and the order:2 item follows it.
    assert!((row.children[1].rect.width - 20.0).abs() < 0.01);
    assert!(
        (row.children[1].rect.x - (row.children[0].rect.x + 10.0)).abs() < 0.01,
        "the second item starts where the first ends: {} vs {}",
        row.children[1].rect.x,
        row.children[0].rect.x + 10.0
    );
}

#[test]
fn equal_order_keeps_the_source_order() {
    let root = layout(
        "<div class='row'><div class='a'></div><div class='b'></div></div>",
        ".row { display: flex; } .a { width: 10px; height: 10px; } \
         .b { width: 20px; height: 10px; }",
    );
    let row = the_flex_box(&root);
    assert!((row.children[0].rect.width - 10.0).abs() < 0.01);
    assert!((row.children[1].rect.width - 20.0).abs() < 0.01);
    assert!((row.children[0].rect.x - row.rect.x).abs() < 0.01);
}

#[test]
fn a_negative_order_moves_an_item_to_the_front() {
    let root = layout(
        "<div class='row'><div class='a'></div><div class='b'></div><div class='c'></div></div>",
        ".row { display: flex; } div { height: 10px; } \
         .a { width: 10px; } .b { width: 20px; } .c { width: 30px; order: -1; }",
    );
    let row = the_flex_box(&root);
    assert_eq!(row.children.len(), 3);
    // The order:-1 item (30px wide) is painted and placed first.
    assert!((row.children[0].rect.width - 30.0).abs() < 0.01);
    assert!((row.children[1].rect.width - 10.0).abs() < 0.01);
    assert!((row.children[2].rect.width - 20.0).abs() < 0.01);
}
