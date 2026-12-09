//! `auto` margins on flex items: the free space on a line is shared equally
//! between them, and they take precedence over `justify-content`.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str, css: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet(&format!("body{{margin:0}}{css}"));
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn flex_of(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Flex {
        return Some(b);
    }
    b.children.iter().find_map(flex_of)
}

fn assert_near(got: f32, want: f32, what: &str) {
    assert!(
        (got - want).abs() < 0.5,
        "{what}: expected {want}, got {got}"
    );
}

#[test]
fn both_auto_margins_centre_the_item() {
    let root = layout(
        "<div class='c'><div class='i'></div></div>",
        ".c{display:flex;width:300px}\
         .i{width:100px;height:20px;margin-left:auto;margin-right:auto}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.x, 100.0, "item centred in 300 px");
}

#[test]
fn the_margin_shorthand_auto_centres_the_item_too() {
    let root = layout(
        "<div class='c'><div class='i'></div></div>",
        ".c{display:flex;width:300px}.i{width:100px;height:20px;margin:auto}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.x, 100.0, "item centred in 300 px");
}

#[test]
fn a_single_auto_margin_pushes_the_item_to_the_far_side() {
    let root = layout(
        "<div class='c'><div class='i'></div></div>",
        ".c{display:flex;width:300px}\
         .i{width:100px;height:20px;margin-left:auto}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.x, 200.0, "item pushed to the right");
}

#[test]
fn two_centred_items_share_the_free_space_equally() {
    let root = layout(
        "<div class='c'><div class='i'></div><div class='i'></div></div>",
        ".c{display:flex;width:300px}.i{width:50px;height:20px;margin:auto}",
    );
    let flex = flex_of(&root).expect("the flex container");
    // 200 px free across four auto margins: 50 px each, so the first item
    // starts 50 px in and the second one after both of its margins.
    assert_near(flex.children[0].rect.x, 50.0, "first item x");
    assert_near(flex.children[1].rect.x, 200.0, "second item x");
}

#[test]
fn auto_margins_win_over_justify_content() {
    let root = layout(
        "<div class='c'><div class='i'></div></div>",
        ".c{display:flex;width:300px;justify-content:flex-end}\
         .i{width:100px;height:20px;margin:auto}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.x, 100.0, "centred, not packed right");
}
