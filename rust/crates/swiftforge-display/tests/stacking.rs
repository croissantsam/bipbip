#![cfg(target_os = "macos")]
//! `z-index` and stacking contexts: paint order is no longer purely structural.
//! Inside one context, in-flow content paints in document order, then positioned
//! boxes by ascending `z-index`; a stacking context paints as one unit, so its
//! descendants can never be lifted past a sibling of the context.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn list(css: &str, html: &str) -> (LayoutBox, DisplayList) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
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

/// The display-list index of the background fill of the box holding `text`.
fn fill_index(list: &DisplayList, root: &LayoutBox, text: &str) -> usize {
    let node = find(root, text).expect("the box").node.0;
    list.items
        .iter()
        .position(|item| item.node == node && matches!(item.paint, Paint::FillRect { .. }))
        .expect("a background fill")
}

#[test]
fn z_index_paints_a_positioned_box_above_a_later_sibling() {
    let (root, list) = list(
        ".a{position:absolute;z-index:1;width:100px;height:100px;background:#ff0000}\
         .b{width:100px;height:100px;background:#00ff00}",
        "<div class='a'>A</div><div class='b'>B</div>",
    );
    assert!(
        fill_index(&list, &root, "A") > fill_index(&list, &root, "B"),
        "the positioned box with a positive z-index paints above the later in-flow sibling"
    );
}

#[test]
fn a_negative_z_index_paints_before_the_normal_flow() {
    let (root, list) = list(
        ".a{position:absolute;z-index:-1;width:100px;height:100px;background:#ff0000}\
         .b{width:100px;height:100px;background:#00ff00}",
        "<div class='a'>A</div><div class='b'>B</div>",
    );
    assert!(
        fill_index(&list, &root, "A") < fill_index(&list, &root, "B"),
        "the negative z-index box paints behind the in-flow content"
    );
}

#[test]
fn an_element_never_escapes_its_parent_stacking_context() {
    let (root, list) = list(
        ".ctx{position:relative;z-index:1;width:100px;height:100px}\
         .child{position:absolute;z-index:999;width:50px;height:50px;background:#0000ff}\
         .after{position:absolute;z-index:2;width:100px;height:100px;background:#ff0000}",
        "<div class='ctx'><div class='child'>child</div></div>\
         <div class='after'>after</div>",
    );
    assert!(
        fill_index(&list, &root, "child") < fill_index(&list, &root, "after"),
        "a child z-index orders it inside its context, never past a sibling of the context"
    );
}

#[test]
fn opacity_creates_a_stacking_context() {
    let (root, list) = list(
        ".ctx{opacity:0.5;width:100px;height:100px}\
         .child{position:absolute;z-index:999;width:50px;height:50px;background:#0000ff}\
         .after{position:absolute;z-index:0;width:100px;height:100px;background:#ff0000}",
        "<div class='ctx'><div class='child'>child</div></div>\
         <div class='after'>after</div>",
    );
    assert!(
        fill_index(&list, &root, "child") < fill_index(&list, &root, "after"),
        "the translucent box paints as one context, so its child stays below the sibling"
    );
}

#[test]
fn transform_creates_a_stacking_context() {
    let (root, list) = list(
        ".ctx{transform:translate(10px, 0px);width:100px;height:100px}\
         .child{position:absolute;z-index:999;width:50px;height:50px;background:#0000ff}\
         .after{position:absolute;z-index:0;width:100px;height:100px;background:#ff0000}",
        "<div class='ctx'><div class='child'>child</div></div>\
         <div class='after'>after</div>",
    );
    assert!(
        fill_index(&list, &root, "child") < fill_index(&list, &root, "after"),
        "the transformed box paints as one context, so its child stays below the sibling"
    );
}
