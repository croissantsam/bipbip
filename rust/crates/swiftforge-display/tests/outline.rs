#![cfg(target_os = "macos")]
//! `outline` is a ring just outside the border box: it is painted as a border ring
//! of an inflated rect, and it takes no part in layout.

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

/// The `(rect, top, colors, styles, radius)` of every border-ring op of `node`.
fn rings(list: &DisplayList, node: u32) -> Vec<((f32, f32, f32, f32), f32, [(u8, u8, u8, f32); 4], [u8; 4], f32)> {
    let mut out = Vec::new();
    for item in &list.items {
        if let Paint::BorderRect { rect, top, colors, styles, border_radius, .. } = &item.paint {
            if item.node == node {
                out.push(((rect.x, rect.y, rect.width, rect.height), *top, *colors, *styles, *border_radius));
            }
        }
    }
    out
}

#[test]
fn the_outline_is_a_ring_outside_the_border_box() {
    // A 100x50 box at (10, 10) with a 4px outline: the ring is the same band on a
    // 108x58 rect at (6, 6), so it lies entirely outside the box.
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; margin: 10px; \
         outline: 4px solid #00ff00'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!((div.rect.x, div.rect.y), (10.0, 10.0), "the box itself is unmoved");
    assert_eq!((div.rect.width, div.rect.height), (100.0, 50.0), "and unsized by it");

    let found = rings(&list, div.node.0);
    assert_eq!(found.len(), 1, "one ring, and no border to draw");
    let ((x, y, w, h), width, colors, styles, radius) = found[0];
    assert_eq!((x, y, w, h), (6.0, 6.0, 108.0, 58.0), "the box inflated by the outline");
    assert_eq!(width, 4.0, "a 4px band on every side");
    assert_eq!(colors, [(0, 255, 0, 1.0); 4], "the outline's color");
    assert_eq!(styles, [0; 4], "solid");
    assert_eq!(radius, 0.0, "square corners: the box has no border-radius");
}

#[test]
fn the_ring_follows_the_box_border_radius() {
    // A 20px radius on the box puts 20px on the ring's inner edge and 30px on its
    // outer one — the same `offset + width` its rect is laid outwards — so the op
    // carries `border-radius + outline-offset + outline-width`.
    let (root, list) = list(
        "<div style='width: 100px; height: 100px; margin: 10px; border-radius: 20px; \
         outline: 4px solid #00ff00; outline-offset: 6px'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    let found = rings(&list, div.node.0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].4, 30.0, "20 + 6 + 4, the ring's outer radius");

    // A negative offset pulls the radius back with the ring: at `offset: -4px` the
    // ring sits on the border box itself and takes the box's own radius.
    let (root, shifted) = self::list(
        "<div style='width: 100px; height: 100px; margin: 10px; border-radius: 20px; \
         outline: 4px solid #00ff00; outline-offset: -4px'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(rings(&shifted, div.node.0)[0].4, 20.0, "the border box's radius");

    // A square box stays square: the offset must not invent a radius.
    let (root, square) = self::list(
        "<div style='width: 100px; height: 100px; margin: 10px; \
         outline: 4px solid #00ff00; outline-offset: 6px'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!(rings(&square, div.node.0)[0].4, 0.0, "square corners stay square");
}

#[test]
fn an_outline_takes_no_space() {
    // The second box starts right after the first one's border box: the 20px
    // outline of the first neither pushed it down nor widened anything.
    let (root, _) = list(
        "<div style='width: 100px; height: 50px; outline: 20px solid #ff0000'>a</div>\
         <div style='width: 100px; height: 30px'>b</div>",
    );
    let first = find(&root, "a").expect("the first block");
    let second = find(&root, "b").expect("the second block");
    assert_eq!(second.rect.y, 50.0, "the sibling sits at the border box's bottom");
    assert_eq!(second.rect.x, 0.0, "and is not pushed sideways");
    assert_eq!(first.rect.height, 50.0, "the outlined box keeps its height");
}

#[test]
fn outline_offset_lays_the_ring_away_from_the_border_box() {
    // `outline-offset: 6px` leaves a 6px gap between the border box and the ring:
    // the band is laid on a rect inflated by `offset + width`, 10px here, so a
    // 100x50 box at (10, 10) gives a 120x70 rect at (0, 0) whose 4px band starts
    // 6px outside the box.
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; margin: 10px; \
         outline: 4px solid #00ff00; outline-offset: 6px'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    assert_eq!((div.rect.x, div.rect.y), (10.0, 10.0), "the box is unmoved by it");
    assert_eq!(div.outline_offset, 6.0, "the offset is resolved onto the box");

    let found = rings(&list, div.node.0);
    assert_eq!(found.len(), 1, "still one ring");
    let ((x, y, w, h), width, ..) = found[0];
    assert_eq!((x, y, w, h), (0.0, 0.0, 120.0, 70.0), "the box inflated by offset + width");
    assert_eq!(width, 4.0, "and the band is still the outline's own width");
}

#[test]
fn a_negative_outline_offset_pulls_the_ring_inside_the_border_box() {
    // An offset of -4px with a 4px outline cancels the ring's own thickness: the
    // band is laid on the border box itself and paints over the box's outer 4px.
    let (root, list) = list(
        "<div style='width: 100px; height: 50px; margin: 10px; \
         outline: 4px solid #00ff00; outline-offset: -4px'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    let found = rings(&list, div.node.0);
    assert_eq!(found.len(), 1);
    let ((x, y, w, h), width, ..) = found[0];
    assert_eq!((x, y, w, h), (10.0, 10.0, 100.0, 50.0), "the border box itself");
    assert_eq!(width, 4.0, "banded inwards from its edge");

    // The offset is not part of the `outline` shorthand, and on its own it paints
    // nothing: there is still no outline to move.
    let (root, list) = self::list("<div style='width: 10px; height: 10px; outline-offset: 6px'>x</div>");
    let div = find(&root, "x").expect("the block");
    assert!(rings(&list, div.node.0).is_empty(), "an offset alone is not an outline");
}

#[test]
fn the_outline_style_and_color_are_read() {
    // A style with no `outline-style` paints nothing, as in CSS: the initial value
    // is `none`.
    let (root, list) = list("<div style='width: 10px; height: 10px; outline-width: 5px'>x</div>");
    let div = find(&root, "x").expect("the block");
    assert!(rings(&list, div.node.0).is_empty(), "width alone paints nothing");

    let (root, drawn) = self::list("<div style='width: 10px; height: 10px; outline: 5px'>x</div>");
    let div = find(&root, "x").expect("the block");
    assert!(rings(&drawn, div.node.0).is_empty(), "a shorthand with no style too");

    // The longhands: a dashed blue outline, with the width from the longhand.
    let (root, drawn) = self::list(
        "<div style='width: 10px; height: 10px; outline-style: dashed; \
         outline-width: 5px; outline-color: #0000ff'>x</div>",
    );
    let div = find(&root, "x").expect("the block");
    let found = rings(&drawn, div.node.0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].3, [1; 4], "dashed");
    assert_eq!(found[0].2, [(0, 0, 255, 1.0); 4], "blue");

    // No color named: the outline takes `currentColor`, like a border.
    let (root, drawn) = self::list("<div style='width: 10px; height: 10px; outline: 5px solid'>x</div>");
    let div = find(&root, "x").expect("the block");
    assert_eq!(rings(&drawn, div.node.0)[0].2, [(0, 0, 0, 1.0); 4], "currentColor");
}
