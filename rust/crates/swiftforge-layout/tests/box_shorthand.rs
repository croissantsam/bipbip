#![cfg(target_os = "macos")]
//! `padding` and `margin` shorthands with two, three or four values set the four
//! sides, and a longhand written after the shorthand still wins.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn find<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.text.trim() == text {
        return Some(b);
    }
    b.children.iter().find_map(|child| find(child, text))
}

fn parent_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| parent_of(child, text))
}

#[test]
fn two_values_set_left_and_right() {
    let padded = layout("<div style='padding: 0 20px'>x</div>");
    let plain = layout("<div>x</div>");
    let block = parent_of(&padded, "x").expect("the block around it");
    let bare = parent_of(&plain, "x").expect("the block without padding");
    assert_eq!(block.padding.left, 20.0, "padding: 0 20px sets the left side");
    assert_eq!(block.padding.right, 20.0, "and the right side");
    assert_eq!(block.padding.top, 0.0, "the top stays at zero");
    assert!(
        (bare.rect.width - block.rect.width - 40.0).abs() < 0.5,
        "the padding comes out of the content width: {} vs {}",
        bare.rect.width,
        block.rect.width
    );
    // The box's content starts inside its own padding.
    let text = find(&padded, "x").expect("the text");
    assert!(
        (text.rect.x - block.rect.x).abs() < 0.5,
        "the text starts at the content origin: {} vs {}",
        text.rect.x,
        block.rect.x
    );
}

#[test]
fn three_values_pick_their_sides() {
    let root = layout("<div style='margin: 10px 20px 30px'>x</div>");
    let block = parent_of(&root, "x").expect("the block");
    assert_eq!(block.margin.top, 10.0);
    assert_eq!(block.margin.right, 20.0);
    assert_eq!(block.margin.bottom, 30.0);
    assert_eq!(block.margin.left, 20.0, "the third value is the bottom only");
}

#[test]
fn a_longhand_after_the_shorthand_wins() {
    let root = layout("<div style='padding: 10px; padding-top: 3px'>x</div>");
    let block = parent_of(&root, "x").expect("the block");
    assert_eq!(block.padding.top, 3.0, "the longhand overrides the top");
    assert_eq!(block.padding.left, 10.0, "the other sides keep the shorthand");
    assert_eq!(block.padding.bottom, 10.0);
}
