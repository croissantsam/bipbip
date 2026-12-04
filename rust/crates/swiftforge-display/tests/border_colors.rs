#![cfg(target_os = "macos")]
//! The border ring carries one color per side — top, right, bottom, left — with
//! its own alpha, so a box can paint four different edges.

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

/// The colors of the border op of a box with `style`.
fn colors_of(style: &str) -> [(u8, u8, u8, f32); 4] {
    let (root, list) = list(&format!(
        "<div style='width: 100px; height: 50px; {style}'>x</div>"
    ));
    let div = find(&root, "x").expect("the block");
    for item in &list.items {
        if let Paint::BorderRect { colors, .. } = &item.paint {
            if item.node == div.node.0 {
                return *colors;
            }
        }
    }
    panic!("no border painted");
}

#[test]
fn the_four_value_shorthand_maps_one_color_per_side() {
    // `border-color` follows top, right, bottom, left, like every 4-value
    // shorthand.
    let colors = colors_of("border: 10px solid #000000; border-color: #ff0000 #00ff00 #0000ff #000000");
    assert_eq!(colors[0], (255, 0, 0, 1.0), "top is red");
    assert_eq!(colors[1], (0, 255, 0, 1.0), "right is green");
    assert_eq!(colors[2], (0, 0, 255, 1.0), "bottom is blue");
    assert_eq!(colors[3], (0, 0, 0, 1.0), "left is black");
}

#[test]
fn the_per_side_longhands_are_read_independently() {
    let colors = colors_of(
        "border: 10px solid #000000; border-top-color: #ff0000; border-left-color: #00ff00",
    );
    assert_eq!(colors[0], (255, 0, 0, 1.0), "the top longhand");
    assert_eq!(colors[3], (0, 255, 0, 1.0), "the left longhand");
    assert_eq!(colors[1], (0, 0, 0, 1.0), "the others keep the shorthand");
    assert_eq!(colors[2], (0, 0, 0, 1.0));
}

#[test]
fn a_side_that_does_not_paint_has_a_transparent_color() {
    // Only the left side paints: the other three are transparent, so a painter
    // that colors a pixel by its side can never pick them by accident.
    let colors = colors_of("border-left: 10px solid #00ff00");
    assert_eq!(colors[3], (0, 255, 0, 1.0), "the left side");
    for side in 0..3 {
        assert_eq!(colors[side].3, 0.0, "side {side} does not paint");
    }
}

#[test]
fn the_alpha_of_each_side_is_carried() {
    let colors = colors_of("border: 4px solid; border-color: #ffffff; border-bottom-color: rgba(255, 255, 255, 0.25)");
    assert_eq!(colors[0], (255, 255, 255, 1.0), "an opaque side");
    let (r, g, b, a) = colors[2];
    assert_eq!((r, g, b), (255, 255, 255), "white stays white when composited");
    assert!((a - 0.25).abs() < 0.01, "the bottom's own alpha: {a}");
}
