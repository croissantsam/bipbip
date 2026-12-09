#![cfg(target_os = "macos")]
//! An `inset` `box-shadow` is emitted against the padding box, between the
//! background and the border ring — the geometry the painter then fills.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn list(html: &str) -> (LayoutBox, DisplayList) {
    let doc = parse(html);
    let sheet = parse_stylesheet("body { margin: 0 }");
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

/// The paint ops of one box, in order, named by kind.
fn ops(list: &DisplayList, node: u32) -> Vec<&'static str> {
    list.items
        .iter()
        .filter(|item| item.node == node)
        .map(|item| match &item.paint {
            Paint::BoxShadow { inset: true, .. } => "inset shadow",
            Paint::BoxShadow { inset: false, .. } => "outer shadow",
            Paint::FillRect { .. } => "background",
            Paint::Gradient { .. } => "gradient",
            Paint::BorderRect { .. } => "border",
            Paint::TextRun { .. } => "text",
            _ => "other",
        })
        .collect()
}

/// The `inset` shadow op of `node`.
fn inset_shadow(list: &DisplayList, node: u32) -> (swiftforge_display::Rect, f32, f32) {
    for item in &list.items {
        if let Paint::BoxShadow {
            rect,
            border_radius,
            blur,
            inset: true,
            ..
        } = &item.paint
        {
            if item.node == node {
                return (*rect, *border_radius, *blur);
            }
        }
    }
    panic!("no inset shadow for node {node}");
}

#[test]
fn an_inset_shadow_paints_between_the_background_and_the_border() {
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; padding: 10px; border: 5px solid #0000ff; \
         background: #00ff00; box-shadow: 0 0 4px #ff0000, inset 0 0 6px #ff0000'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(
        ops(&list, div.node.0),
        ["outer shadow", "background", "inset shadow", "border"],
        "an outer shadow is behind the box, an inset one on top of its background"
    );
}

#[test]
fn an_inset_shadow_is_measured_against_the_padding_box() {
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; padding: 10px; border: 5px solid #0000ff; \
         border-radius: 20px; box-shadow: inset 0 0 6px #ff0000'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    let (rect, radius, blur) = inset_shadow(&list, div.node.0);
    let pb = div.padding_rect();
    assert_eq!((rect.x, rect.y), (pb.x, pb.y), "the padding box, not the border");
    assert_eq!((rect.width, rect.height), (pb.width, pb.height));
    assert_eq!(pb.width, 120.0, "100 content + 20 padding");
    assert_eq!(
        radius, 15.0,
        "the inner radius: 20 minus the 5px border"
    );
    assert_eq!(blur, 6.0, "the blur is carried through unchanged");
}

#[test]
fn a_box_without_a_border_shadows_its_own_edges() {
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; box-shadow: inset 0 2px 0 #ff0000'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    let (rect, radius, _) = inset_shadow(&list, div.node.0);
    assert_eq!((rect.x, rect.y, rect.width, rect.height), (0.0, 0.0, 100.0, 50.0));
    assert_eq!(radius, 0.0, "square corners by default");
}

#[test]
fn an_inset_shadow_carries_the_ancestor_clip() {
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; overflow: hidden'>\
         <div style='width: 100px; height: 50px; box-shadow: inset 0 0 4px #f00'>x</div></div>",
    );
    let div = find(&root, "x").expect("the block");
    let clip = list
        .items
        .iter()
        .find(|item| item.node == div.node.0 && matches!(item.paint, Paint::BoxShadow { .. }))
        .and_then(|item| item.clip);
    assert!(
        clip.is_some(),
        "the shadow is clipped like the rest of the box's paint"
    );
}
