//! Percentage `top` and the negative `calc()` that centres a fixed-size card.
//!
//! The Speedometer 3.1 start page centres its 850×650 card with `top: 50%;
//! left: 50%` and `margin: calc(… / -2 - 21px)`. Reading the percentage against
//! the width, or failing the negative division, moves the card down and to the
//! right, so these tests pin the containing block height and the expression.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document_in_viewport, LayoutBox};

fn layout(html: &str, css: &str, width: f32, height: f32) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(&format!("body{{margin:0}}{css}"));
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document_in_viewport(&doc, &styles, width, height);
    (doc, root)
}

fn find_class<'a>(b: &'a LayoutBox, class: &str, doc: &Document) -> Option<&'a LayoutBox> {
    let has = doc
        .node(b.node)
        .attributes()
        .get("class")
        .map(|c| c.split_ascii_whitespace().any(|c| c == class))
        .unwrap_or(false);
    if has {
        return Some(b);
    }
    b.children.iter().find_map(|c| find_class(c, class, doc))
}

#[test]
fn a_percentage_top_measures_the_containing_block_height() {
    let (doc, root) = layout(
        "<main><div class='card'>x</div></main>",
        ".card{position:absolute;top:50%;left:25%;width:100px;height:40px}",
        1000.0,
        800.0,
    );
    let card = find_class(&root, "card", &doc).expect("the card");
    assert!(
        (card.rect.y - 400.0).abs() < 1.0,
        "top: 50% of an 800px containing block is 400, got {}",
        card.rect.y
    );
    assert!(
        (card.rect.x - 250.0).abs() < 1.0,
        "left: 25% of a 1000px containing block is 250, got {}",
        card.rect.x
    );
}

#[test]
fn a_percentage_top_inside_a_positioned_box_measures_that_box() {
    let (doc, root) = layout(
        "<div class='p'><div class='c'>x</div></div>",
        ".p{position:relative;width:200px;height:300px}\
         .c{position:absolute;top:50%;width:10px;height:10px}",
        1000.0,
        800.0,
    );
    let child = find_class(&root, "c", &doc).expect("the child");
    assert!(
        (child.rect.y - 150.0).abs() < 1.0,
        "top: 50% of the 300px positioned parent is 150, got {}",
        child.rect.y
    );
}

#[test]
fn an_absolute_child_measures_from_the_padding_box() {
    // `top: 0; left: 0` sits on the padding edge, not one padding inside the
    // content box. A logo at `left: -70px` then lands 70px left of the card, as
    // the Speedometer start page expects.
    let (doc, root) = layout(
        "<div class='p'><span class='c'>x</span></div>",
        ".p{position:relative;width:200px;height:100px;padding:20px}\
         .c{position:absolute;top:0;left:0;width:10px;height:10px}",
        1000.0,
        800.0,
    );
    let child = find_class(&root, "c", &doc).expect("the child");
    assert!(
        child.rect.x.abs() < 1.0 && child.rect.y.abs() < 1.0,
        "the child sits on the padding edge at 0,0, got {}, {}",
        child.rect.x,
        child.rect.y
    );
}

#[test]
fn a_relative_top_percentage_moves_the_box_inside_its_parent() {
    let (doc, root) = layout(
        "<div class='p'><div class='r'>x</div></div>",
        ".p{width:200px;height:300px}.r{position:relative;top:25%;height:10px}",
        1000.0,
        800.0,
    );
    let moved = find_class(&root, "r", &doc).expect("the relative box");
    assert!(
        (moved.rect.y - 75.0).abs() < 1.0,
        "top: 25% of 300px moves the box 75px down, got {}",
        moved.rect.y
    );
}

#[test]
fn a_half_offset_and_a_negative_half_margin_centre_a_card() {
    // The Speedometer start page: 850x650 content, 15px padding, 6px border, all
    // pulled back by half its own size plus its edges.
    let css = ".card{position:absolute;width:850px;height:650px;top:50%;left:50%;\
               margin-top:calc(650px / -2 - 15px - 6px);\
               margin-left:calc(850px / -2 - 15px - 6px);\
               padding:15px;border:6px solid #000}";
    let (doc, root) = layout("<main><div class='card'>x</div></main>", css, 1000.0, 800.0);
    let card = find_class(&root, "card", &doc).expect("the card");
    // `left: 50%` puts the margin edge at 500; the -446px margin pulls the border
    // edge back to 54, and 6px of border plus 15px of padding make the content
    // box start at 75. The card's 892px border box is then centred in 1000px.
    assert!(
        (card.rect.x - 75.0).abs() < 1.0,
        "the card content starts at x=75, got {}",
        card.rect.x
    );
    assert!(
        (card.rect.y - 75.0).abs() < 1.0,
        "the card content starts at y=75, got {}",
        card.rect.y
    );
    let border_box = card.border_rect();
    assert!(
        (border_box.x - 54.0).abs() < 1.0 && (border_box.width - 892.0).abs() < 1.0,
        "the border box is 892px wide and starts at 54, got {:?}",
        border_box
    );
}
