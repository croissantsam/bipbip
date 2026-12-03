#![cfg(target_os = "macos")]
//! `flex-wrap: wrap` puts items on further lines, and the container is as tall as
//! the lines it made — so what follows it sits below the last one.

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

const ITEMS: &str = "<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>\
<div style='width: 60px; height: 40px'></div>";

#[test]
fn items_wrap_onto_further_lines() {
    let root = layout(&format!(
        "<div style='display: flex; flex-wrap: wrap; width: 200px'>{ITEMS}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    let items = &flex.children;
    assert_eq!(items.len(), 4);
    // 60 + 60 + 60 fits in 200; the fourth does not.
    assert_eq!(
        items[0].rect.y, items[1].rect.y,
        "the first three share a line"
    );
    assert_eq!(items[1].rect.y, items[2].rect.y);
    assert!(
        items[3].rect.y > items[0].rect.y + 40.0 - 0.5,
        "the fourth wraps below them: {} vs {}",
        items[3].rect.y,
        items[0].rect.y
    );
    assert!(
        (items[3].rect.x - items[0].rect.x).abs() < 0.5,
        "and starts a new line at the left: {} vs {}",
        items[3].rect.x,
        items[0].rect.x
    );
}

#[test]
fn the_container_is_as_tall_as_its_lines() {
    let root = layout(&format!(
        "<div style='display: flex; flex-wrap: wrap; width: 200px'>{ITEMS}</div>\
         <div style='height: 25px'></div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    let below = flex
        .children
        .iter()
        .max_by(|a, b| a.rect.y.partial_cmp(&b.rect.y).unwrap())
        .map(|last| last.rect.y + last.rect.height)
        .expect("items");
    assert!(
        (flex.rect.height - 80.0).abs() < 0.5,
        "two 40px lines: height {}",
        flex.rect.height
    );
    assert!(
        below <= flex.rect.y + flex.rect.height + 0.5,
        "the last line fits inside the container: {below} vs {}",
        flex.rect.y + flex.rect.height
    );
}

#[test]
fn a_gap_between_lines_is_counted_once() {
    let root = layout(&format!(
        "<div style='display: flex; flex-wrap: wrap; gap: 10px; width: 200px'>{ITEMS}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    let line_one = flex.children[0].rect.y;
    let line_two = flex.children[3].rect.y;
    assert!(
        (line_two - line_one - 50.0).abs() < 0.5,
        "the second line starts one item and one gap lower: {} vs {}",
        line_two - line_one,
        50.0
    );
    assert!(
        (flex.rect.height - 90.0).abs() < 0.5,
        "40 + 10 + 40, with no gap left after the last line: height {}",
        flex.rect.height
    );
}

#[test]
fn a_wrapped_flex_inside_a_cell_makes_the_row_tall() {
    // A table cell's height is taken before positioning, so the wrapped height has
    // to be known when the flex box is built.
    let root = layout(&format!(
        "<table><tr><td><div style='display: flex; flex-wrap: wrap; width: 120px'>{ITEMS}</div></td></tr></table>"
    ));
    fn find_kind<'a>(b: &'a LayoutBox, kind: BoxKind) -> Option<&'a LayoutBox> {
        if b.kind == kind {
            return Some(b);
        }
        b.children.iter().find_map(|child| find_kind(child, kind))
    }
    let table = find_kind(&root, BoxKind::Table).expect("the table");
    let row = table.children.first().expect("the table row");
    assert!(
        (row.rect.height - 80.0).abs() < 0.5,
        "two 60px-wide items per 120px line, two lines: row height {}",
        row.rect.height
    );
}

#[test]
fn without_wrap_items_stay_on_one_line() {
    let root = layout(&format!(
        "<div style='display: flex; width: 200px'>{ITEMS}</div>"
    ));
    let flex = flex_of(&root).expect("the flex container");
    let y = flex.children[0].rect.y;
    for item in &flex.children {
        assert!(
            (item.rect.y - y).abs() < 0.5,
            "no line break without flex-wrap: {} vs {y}",
            item.rect.y
        );
    }
}
