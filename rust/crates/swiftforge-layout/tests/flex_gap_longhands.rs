//! `row-gap` and `column-gap` on a flex container: one of them is the gap
//! between the items on the main axis, the other one between the lines.
//!
//! A row container spaces its items with `column-gap` and its lines with
//! `row-gap`; a column container is the other way round. Each longhand falls
//! back to the `gap` shorthand, which sets both.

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

const ROW_ITEMS: &str = "<div class='i'></div><div class='i'></div>";
const WRAP_ITEMS: &str = "<div class='i'></div><div class='i'></div>\
<div class='i'></div><div class='i'></div>";

#[test]
fn column_gap_spaces_the_items_of_a_row() {
    let root = layout(
        &format!("<div class='c'>{ROW_ITEMS}</div>"),
        ".c{display:flex;width:300px;column-gap:20px}.i{width:50px;height:20px}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.x, 0.0, "first item x");
    assert_near(flex.children[1].rect.x, 70.0, "second item x");
}

#[test]
fn row_gap_spaces_the_lines_of_a_wrapping_row() {
    // Three 60 px items fit in 200 px; the fourth wraps onto a second line,
    // which `row-gap` puts 10 px below the first one.
    let root = layout(
        &format!("<div class='c'>{WRAP_ITEMS}</div>"),
        ".c{display:flex;flex-wrap:wrap;width:200px;row-gap:10px}\
         .i{width:60px;height:40px}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[0].rect.y, 0.0, "first line y");
    assert_near(flex.children[3].rect.y, 50.0, "second line y");
    // `row-gap` is the cross gap here, so the items on a line stay adjacent.
    assert_near(flex.children[1].rect.x, 60.0, "no main-axis gap");
    assert_near(flex.rect.height, 90.0, "two 40 px lines and one gap");
}

#[test]
fn row_gap_is_the_main_gap_of_a_column() {
    let root = layout(
        &format!("<div class='c'>{ROW_ITEMS}</div>"),
        ".c{display:flex;flex-direction:column;row-gap:15px}.i{width:50px;height:20px}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.rect.height, 55.0, "two 20 px items and one gap");
    assert_near(flex.children[1].rect.y - flex.rect.y, 35.0, "second item y");
}

#[test]
fn the_gap_shorthand_still_sets_both_on_a_row() {
    let root = layout(
        &format!("<div class='c'>{WRAP_ITEMS}</div>"),
        ".c{display:flex;flex-wrap:wrap;width:200px;gap:10px}\
         .i{width:60px;height:40px}",
    );
    let flex = flex_of(&root).expect("the flex container");
    assert_near(flex.children[1].rect.x, 70.0, "main-axis gap");
    assert_near(flex.children[3].rect.y, 50.0, "cross-axis gap");
}
