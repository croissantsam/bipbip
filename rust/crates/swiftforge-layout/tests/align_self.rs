#![cfg(target_os = "macos")]
//! `align-self` on a flex item overrides the container's `align-items`: it is how
//! an item opts out of stretching, or into it.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Flex {
        return Some(b);
    }
    b.children.iter().find_map(flex_of)
}

/// A row with a 40px item and a 20px one, the second carrying `align-self`.
fn row(align_self: &str) -> LayoutBox {
    layout(&format!(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 20px; align-self: {align_self}'></div></div>"
    ))
}

#[test]
fn flex_start_keeps_an_item_at_its_own_height() {
    let root = row("flex-start");
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[1].rect.height, 20.0,
        "align-self: flex-start opts out of the container's stretch"
    );
    assert!(
        (flex.children[1].rect.y - flex.children[0].rect.y).abs() < 0.5,
        "and the item sits at the top of the line"
    );
}

#[test]
fn flex_end_keeps_the_height_and_moves_it_down() {
    let root = row("flex-end");
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children[1].rect.height, 20.0);
    assert!(
        (flex.children[1].rect.y - (flex.children[0].rect.y + 20.0)).abs() < 0.5,
        "bottom-aligned against the 40px line: {} vs {}",
        flex.children[1].rect.y,
        flex.children[0].rect.y
    );
}

#[test]
fn center_keeps_the_height_and_centres_it() {
    let root = row("center");
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children[1].rect.height, 20.0);
    assert!(
        (flex.children[1].rect.y - (flex.children[0].rect.y + 10.0)).abs() < 0.5,
        "centred in the line: {} vs {}",
        flex.children[1].rect.y,
        flex.children[0].rect.y
    );
}

#[test]
fn stretch_opts_into_the_container_stretch() {
    // The container packs its items at the top; this one asks to fill the line.
    let root = layout(
        "<div style='display: flex; align-items: flex-start; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 20px; align-self: stretch'></div></div>",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[1].rect.height, 40.0,
        "align-self: stretch fills the line even when the container does not stretch"
    );
}

#[test]
fn auto_follows_the_container() {
    let root = layout(
        "<div style='display: flex; align-items: center; width: 200px'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 20px; align-self: auto'></div></div>",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(flex.children[1].rect.height, 20.0, "auto does not stretch");
    assert!(
        (flex.children[1].rect.y - (flex.children[0].rect.y + 10.0)).abs() < 0.5,
        "it centres like the container's align-items: center"
    );
}

#[test]
fn align_self_works_in_a_column_too() {
    let root = layout(
        "<div style='display: flex; flex-direction: column; width: 200px'>\
         <div style='height: 20px; width: 60px'></div>\
         <div style='height: 20px; width: 30px; align-self: flex-end'></div></div>",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_eq!(
        flex.children[0].rect.width, 200.0,
        "the container's stretch fills the first item's width"
    );
    assert_eq!(
        flex.children[1].rect.width, 30.0,
        "align-self: flex-end leaves the second at its own width"
    );
    assert!(
        (flex.children[1].rect.x - (flex.children[0].rect.x + 170.0)).abs() < 0.5,
        "and pushes it to the right of the 200px container: {} vs {}",
        flex.children[1].rect.x,
        flex.children[0].rect.x
    );
}
