#![cfg(target_os = "macos")]
//! The line style is per side: a box can be solid on three edges and dashed on the
//! fourth, and each side cuts its dashes from its own width.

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

/// The per-side styles of the border op of a box with `style`.
fn styles_of(style: &str) -> [u8; 4] {
    let (root, list) = list(&format!(
        "<div style='width: 100px; height: 50px; {style}'>x</div>"
    ));
    let div = find(&root, "x").expect("the block");
    for item in &list.items {
        if let Paint::BorderRect { styles, .. } = &item.paint {
            if item.node == div.node.0 {
                return *styles;
            }
        }
    }
    panic!("no border painted");
}

#[test]
fn the_four_value_shorthand_maps_one_style_per_side() {
    // `border-style` follows top, right, bottom, left.
    let styles = styles_of("border: 10px solid #000000; border-style: solid dashed dotted solid");
    assert_eq!(styles, [0, 1, 2, 0], "solid, dashed, dotted, solid");
}

#[test]
fn each_side_keeps_its_own_style_on_a_mixed_ring() {
    // The interesting case: three solid edges and one dashed, then one dotted.
    let styles = styles_of(
        "border: 10px solid #ff0000; border-top-style: dashed; border-left-style: dotted",
    );
    assert_eq!(styles, [1, 0, 0, 2], "top dashed, right and bottom solid, left dotted");

    // A style change does not touch the widths that were already resolved.
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; border: 10px solid #ff0000; \
         border-top-style: dashed'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    for item in &list.items {
        if let Paint::BorderRect { top, right, bottom, left, .. } = &item.paint {
            assert_eq!((*top, *right, *bottom, *left), (10.0, 10.0, 10.0, 10.0));
        }
    }
    assert_eq!(div.border_styles, [1, 0, 0, 0], "and only the top changed");
}

#[test]
fn a_side_that_does_not_paint_contributes_no_style() {
    // Only the left side has a width, so only its style is recorded: the dashed
    // box-wide style reaches it and the widthless sides hold nothing.
    let styles = styles_of("border-style: dashed; border-width: 0 0 0 10px");
    assert_eq!(styles, [0, 0, 0, 1], "the left side alone");

    // And a side whose style is `none` does not paint at all, even with a width.
    let styles = styles_of("border-style: dashed; border-top-style: none; border-width: 10px");
    assert_eq!(styles, [0, 1, 1, 1], "the top is out of the ring, not solid");
}
