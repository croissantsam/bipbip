#![cfg(target_os = "macos")]
//! `border-style: dashed` / `dotted` reach the paint op; a side that disagrees
//! falls back to a solid ring.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn list(html: &str) -> (LayoutBox, DisplayList) {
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

/// The `style` of the border op of `node`.
fn border_style(list: &DisplayList, node: u32) -> u8 {
    for item in &list.items {
        if let Paint::BorderRect { style, .. } = &item.paint {
            if item.node == node {
                return *style;
            }
        }
    }
    panic!("no border for node {node}");
}

/// A 10px border of `style`, and the style its op carries.
fn style_of(style: &str) -> u8 {
    let (root, list) = list(&format!(
        "<div style='width: 100px; height: 50px; border: 10px {style} #ff0000'>x</div>"
    ));
    let div = find(&root, "x").expect("the block");
    border_style(&list, div.node.0)
}

#[test]
fn dashed_and_dotted_reach_the_paint_op() {
    assert_eq!(style_of("dashed"), 1, "dashed");
    assert_eq!(style_of("dotted"), 2, "dotted");
    assert_eq!(style_of("solid"), 0, "solid stays solid");
}

#[test]
fn a_style_we_do_not_cut_is_a_solid_ring() {
    // `double`, `groove`, `ridge`, `inset` and `outset` are parsed as borders and
    // painted as lines, not cut into dashes.
    for style in ["double", "groove", "ridge", "inset", "outset"] {
        assert_eq!(style_of(style), 0, "{style}");
    }
}

#[test]
fn sides_that_disagree_fall_back_to_a_solid_ring() {
    // A per-side dash phase is not modelled, so a mixed ring is drawn whole.
    let (root, drawn) = self::list(
        "<div style='width: 100px; height: 50px; border: 10px dashed #ff0000; \
         border-left-style: solid'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(border_style(&drawn, div.node.0), 0, "dashed + solid");

    // All four sides dashed is dashed.
    let (root, drawn) = self::list(
        "<div style='width: 100px; height: 50px; border-width: 10px; \
         border-color: #ff0000; border-style: dashed'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(border_style(&drawn, div.node.0), 1);
}

#[test]
fn the_longhand_style_is_read_per_side() {
    // `border-top-style` alone still gives a dashed ring on its own.
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; border: 10px solid #ff0000; \
         border-top-style: dotted'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(
        border_style(&list, div.node.0),
        0,
        "one dotted side among solid ones is a solid ring"
    );
}
