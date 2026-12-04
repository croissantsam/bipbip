#![cfg(target_os = "macos")]
//! Border precedence: the narrower form wins. A side's longhand beats the side's
//! shorthand, which beats the box-wide longhand, which beats the box-wide
//! shorthand — `border-left: solid` overrides `border-style: dashed`.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

fn resolved(style: &str) -> LayoutBox {
    let root = layout(&format!(
        "<div style='width: 100px; height: 50px; {style}'>x</div>"
    ));
    block_of(&root, "x").expect("the block").clone()
}

#[test]
fn the_side_shorthand_beats_the_box_wide_style() {
    // Only the left side paints, so the ring's style is the left side's alone:
    // dotted from `border-left`, not dashed from the box-wide `border-style`.
    let b = resolved("border-width: 0 0 0 10px; border-style: dashed; border-left: dotted");
    assert_eq!(b.border.left, 10.0, "the left side paints");
    assert_eq!(b.border_styles[3], 2, "…dotted, from the side shorthand");

    // `solid` on the side is a solid left edge, even under `border-style: dashed`.
    let b = resolved("border-width: 0 0 0 10px; border-style: dashed; border-left: solid");
    assert_eq!(b.border_styles[3], 0, "solid, from the side shorthand");

    // And the box-wide longhand beats the box-wide shorthand where no side names
    // a style: every side that paints is dotted.
    let b = resolved("border: 10px dashed #ff0000; border-style: dotted");
    assert_eq!(b.border_styles, [2; 4], "dotted, from border-style");
    assert_eq!(b.border.top, 10.0, "with the shorthand's width");
}

#[test]
fn the_side_longhand_beats_the_side_shorthand() {
    let b = resolved(
        "border-width: 0 0 0 10px; border-left: 20px dashed #00ff00; \
         border-left-width: 2px; border-left-style: solid; border-left-color: #ff0000",
    );
    assert_eq!(b.border.left, 2.0, "the longhand width wins");
    assert_eq!(b.border_styles[3], 0, "the longhand style wins");
    assert_eq!(
        b.border_colors[3],
        Some((255, 0, 0, 1.0)),
        "and so does the longhand color (the left side is index 3)"
    );
}

#[test]
fn the_side_shorthand_beats_the_box_wide_width_and_color() {
    // `10px` here beats `border-width: 2px`…
    let b = resolved("border-style: solid; border-width: 2px; border-left: 20px solid #ff0000");
    assert_eq!(b.border.left, 20.0, "the side shorthand's width");
    assert_eq!(b.border.top, 2.0, "while the other sides keep the box-wide one");
    assert_eq!(b.border.right, 2.0);
    assert_eq!(b.border.bottom, 2.0);

    // …and its color beats `border-color`, on that side only.
    let b = resolved(
        "border-style: solid; border-width: 2px; border-color: #00ff00; \
         border-left: 5px solid #0000ff",
    );
    assert_eq!(
        b.border_colors[3],
        Some((0, 0, 255, 1.0)),
        "the side shorthand's color, not the box-wide one"
    );
    assert_eq!(
        b.border_colors[0],
        Some((0, 255, 0, 1.0)),
        "while the other sides keep the box-wide color"
    );
}

#[test]
fn a_side_that_does_not_paint_does_not_decide_the_line_style() {
    // Four dashed sides from the box-wide style, only the left painting: the ring
    // is dashed, not forced back to solid by the widthless sides.
    let b = resolved(
        "border-style: dashed; border-width: 0 0 0 10px; border-left-color: #ff0000",
    );
    assert_eq!(b.border_styles[3], 1, "the painting side is dashed");
    assert_eq!(b.border.left, 10.0);
    assert_eq!(b.border.top, 0.0);
}
