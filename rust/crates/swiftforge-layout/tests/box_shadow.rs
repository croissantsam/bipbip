#![cfg(target_os = "macos")]
//! `box-shadow` is parsed into layers: offsets, blur, spread and color, with
//! `currentColor` when the layer names none.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox, Shadow};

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

fn shadows(style: &str) -> Vec<Shadow> {
    let root = layout(&format!("<div style='width: 10px; height: 10px; {style}'>x</div>"));
    block_of(&root, "x").expect("the block").shadows.clone()
}

#[test]
fn offsets_blur_spread_and_color_are_parsed() {
    let list = shadows("box-shadow: 0 4px 12px rgba(0, 0, 0, 0.2)");
    assert_eq!(list.len(), 1);
    let s = list[0];
    assert_eq!((s.dx, s.dy), (0.0, 4.0), "the two offsets come first");
    assert_eq!(s.blur, 12.0, "the third length is the blur");
    assert_eq!(s.spread, 0.0, "no spread when only three lengths are given");
    assert_eq!((s.color.0, s.color.1, s.color.2), (0, 0, 0));
    assert!((s.color.3 - 0.2).abs() < 0.01, "alpha kept: {}", s.color.3);
}

#[test]
fn layers_split_on_top_level_commas_only() {
    let list = shadows("box-shadow: 0 2px 4px #ff0000, 1px 3px 5px 7px #0000ff");
    assert_eq!(list.len(), 2, "two layers");
    assert_eq!((list[0].dx, list[0].dy, list[0].blur, list[0].spread), (0.0, 2.0, 4.0, 0.0));
    assert_eq!(list[0].color, (255, 0, 0, 1.0));
    assert_eq!((list[1].dx, list[1].dy, list[1].blur, list[1].spread), (1.0, 3.0, 5.0, 7.0));
    assert_eq!(list[1].color, (0, 0, 255, 1.0));

    // A color function has its own commas: it must not split the layer.
    let list = shadows("box-shadow: 1px 1px 0 rgba(0, 0, 0, 0.5)");
    assert_eq!(list.len(), 1);
    assert!((list[0].color.3 - 0.5).abs() < 0.01);
}

#[test]
fn no_color_means_current_color() {
    let list = shadows("color: #00ff00; box-shadow: 1px 1px");
    assert_eq!(list.len(), 1, "offsets alone are a valid layer");
    assert_eq!(list[0].color, (0, 255, 0, 1.0), "currentColor");
    assert_eq!((list[0].blur, list[0].spread), (0.0, 0.0));
}

#[test]
fn none_and_invalid_layers_are_dropped() {
    assert!(shadows("box-shadow: none").is_empty());
    assert!(shadows("box-shadow: 4px").is_empty(), "one offset is invalid");
}

#[test]
fn inset_layers_are_flagged_not_dropped() {
    let list = shadows("box-shadow: inset 0 2px 4px #000");
    assert_eq!(list.len(), 1);
    assert!(list[0].inset, "the layer is cast inwards");
    assert_eq!(
        (list[0].dx, list[0].dy, list[0].blur, list[0].spread),
        (0.0, 2.0, 4.0, 0.0)
    );

    // `inset` is not positional: it may follow the color.
    let list = shadows("box-shadow: 0 2px 4px #000 inset");
    assert!(list[0].inset, "detected after the color");
    assert_eq!((list[0].dx, list[0].dy), (0.0, 2.0), "and is not a length");

    // An outer layer stays outer, and the source order is kept.
    let list = shadows("box-shadow: 0 2px 0 #f00, inset 0 0 4px #000");
    assert_eq!(list.len(), 2);
    assert!(!list[0].inset, "the first layer is the outer one");
    assert!(list[1].inset, "the second is inset");
}
