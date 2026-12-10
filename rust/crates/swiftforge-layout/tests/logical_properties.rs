#![cfg(target_os = "macos")]
//! Logical properties name a side by its meaning in the writing mode. The
//! engine resolves them once, in the cascade's style, before layout reads a
//! physical name — so a box cannot be sized by `width` and positioned by
//! `inset-inline-start` on different axes.
//!
//! The offset tests compare two layouts of the same markup, one with the logical
//! declaration and one without: the user-agent margins (8px on `body`) are part
//! of the absolute position, and only the difference belongs to the property.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

/// The box whose children carry `text`, i.e. the element around that text.
fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

fn block(html: &str) -> (f32, f32, f32, f32) {
    let root = layout(html);
    let b = block_of(&root, "x").expect("the block");
    (b.rect.x, b.rect.y, b.rect.width, b.rect.height)
}

#[test]
fn inline_size_becomes_width_in_a_horizontal_writing_mode() {
    // `horizontal-tb` (the default) sets text along x, so the inline axis is the
    // width: `inline-size` has to size the box exactly as `width` would.
    let root = layout("<div style='inline-size: 120px'>x</div>");
    let b = block_of(&root, "x").expect("the block");
    assert_eq!(b.rect.width, 120.0, "the inline axis is the width");
}

#[test]
fn block_size_becomes_the_height_in_a_horizontal_writing_mode() {
    let root = layout("<div style='block-size: 30px'>x</div>");
    let b = block_of(&root, "x").expect("the block");
    assert_eq!(b.rect.height, 30.0, "the block axis is the height");
}

#[test]
fn inline_size_takes_a_percentage_of_the_containing_block() {
    // A percentage keeps its meaning through the rename: it is still resolved
    // against the space the containing block offers, not against the viewport.
    let (_, _, plain, _) = block("<div style='width: 300px'><div>x</div></div>");
    let (_, _, half, _) =
        block("<div style='width: 300px'><div style='inline-size: 50%'>x</div></div>");
    assert_eq!(plain, 300.0, "the child fills its 300px parent");
    assert_eq!(half, 150.0, "half of the 300px the parent offers");
}

#[test]
fn margin_inline_start_becomes_the_left_margin() {
    let (plain, _, _, _) = block("<div><div>x</div></div>");
    let (moved, _, _, _) = block("<div><div style='margin-inline-start: 25px'>x</div></div>");
    assert_eq!(moved - plain, 25.0, "the inline start moved the box right by 25px");
}

#[test]
fn inset_inline_start_offsets_a_relative_box_on_the_left() {
    let (plain, _, _, _) = block("<div><div style='position: relative'>x</div></div>");
    let (moved, _, _, _) =
        block("<div><div style='position: relative; inset-inline-start: 12px'>x</div></div>");
    assert_eq!(moved - plain, 12.0, "the box moved from the inline start edge");
}

#[test]
fn a_vertical_writing_mode_puts_inline_size_on_the_height() {
    // In `vertical-rl` text runs downwards, so the inline axis is the height.
    // Vertical text layout itself is not implemented; this asserts the axis
    // mapping alone, which is what every later vertical-mode pass will read.
    let (_, _, plain_w, plain_h) = block("<div style='writing-mode: vertical-rl'>x</div>");
    let (_, _, w, h) = block("<div style='writing-mode: vertical-rl; inline-size: 90px'>x</div>");
    assert_eq!(h, 90.0, "the inline axis is the height");
    assert_eq!(w, plain_w, "and the block axis keeps the width it had");
    assert_ne!(plain_h, 90.0, "the plain box is only as tall as its line");
}

#[test]
fn an_authored_physical_size_is_not_overwritten_by_its_logical_twin() {
    let root = layout("<div style='width: 40px; inline-size: 120px'>x</div>");
    let b = block_of(&root, "x").expect("the block");
    assert_eq!(b.rect.width, 40.0, "the physical declaration wins");
}
