#![cfg(target_os = "macos")]
//! A sticky box is laid out exactly where the flow puts it: sticking is a paint
//! time effect, so it must not move in layout nor disturb the boxes around it.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn find<'a>(b: &'a LayoutBox, tag_height: f32) -> Option<&'a LayoutBox> {
    if b.kind != BoxKind::Table && (b.rect.height - tag_height).abs() < 0.01 {
        return Some(b);
    }
    b.children.iter().find_map(|child| find(child, tag_height))
}

#[test]
fn a_sticky_box_stays_where_the_flow_put_it() {
    let root = layout(
        "<div style='height: 50px'></div>\
         <div style='position: sticky; top: 20px; height: 40px'></div>\
         <div style='height: 30px'></div>",
    );
    // The body's own margin (if any) shifts everything equally; the relationships
    // are what matter.
    let sticky = find(&root, 40.0).expect("the sticky box");
    let above = find(&root, 50.0).expect("the box above it");
    let below = find(&root, 30.0).expect("the box below it");
    assert!(
        sticky.rect.y >= above.rect.y + 50.0 - 0.5,
        "the sticky box is not lifted by its top inset: {} vs {}+50",
        sticky.rect.y,
        above.rect.y
    );
    assert!(
        (below.rect.y - (sticky.rect.y + 40.0)).abs() < 0.5,
        "and it still takes its space in the flow: the next box follows it: {} vs {}",
        below.rect.y,
        sticky.rect.y + 40.0
    );
}

#[test]
fn a_relative_box_still_moves() {
    let root = layout(
        "<div style='height: 50px'></div>\
         <div style='position: relative; top: 20px; height: 40px'></div>",
    );
    let moved = find(&root, 40.0).expect("the relative box");
    let above = find(&root, 50.0).expect("the box above it");
    assert!(
        (moved.rect.y - (above.rect.y + 50.0 + 20.0)).abs() < 0.5,
        "a relative box is moved by its inset: {} vs {}",
        moved.rect.y,
        above.rect.y + 50.0 + 20.0
    );
}
