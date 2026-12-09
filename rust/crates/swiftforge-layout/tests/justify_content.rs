//! `justify-content` on the main axis: horizontally for row containers, and
//! vertically for column containers.
//!
//! Row containers: 300 px wide, two 50 px items — free space is 200 px, so every
//! mode has an easily checkable expected pair of x positions.
//! Column containers: 200 px tall, two 25 px items — free space is 150 px, so
//! every mode has an easily checkable expected pair of y positions.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn find<'a>(b: &'a LayoutBox, tag: &str, doc: &Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    for c in &b.children {
        if let Some(f) = find(c, tag, doc) {
            return Some(f);
        }
    }
    None
}

fn layout(html: &str, css: &str) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(&format!("body{{margin:0}}{css}"));
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    (doc, root)
}

const HTML: &str = "<div class='c'><span class='i'>a</span><span class='i'>b</span></div>";
const BASE: &str = ".c{display:flex;width:300px}.i{width:50px;height:20px}";

fn item_xs(html: &str, css: &str) -> (f32, f32) {
    let (doc, root) = layout(html, css);
    let container = find(&root, "div", &doc).expect("flex container");
    assert_eq!(container.children.len(), 2, "two flex items");
    (container.children[0].rect.x, container.children[1].rect.x)
}

/// y positions of the two items, relative to the container's top edge.
fn item_ys(html: &str, css: &str) -> (f32, f32) {
    let (doc, root) = layout(html, css);
    let container = find(&root, "div", &doc).expect("flex container");
    assert_eq!(container.children.len(), 2, "two flex items");
    (
        container.children[0].rect.y - container.rect.y,
        container.children[1].rect.y - container.rect.y,
    )
}

fn assert_ys(got: (f32, f32), want: (f32, f32), mode: &str) {
    assert!(
        (got.0 - want.0).abs() < 1.0 && (got.1 - want.1).abs() < 1.0,
        "{mode}: expected y=({}, {}), got {:?}",
        want.0,
        want.1,
        got
    );
}

fn assert_xs(got: (f32, f32), want: (f32, f32), mode: &str) {
    assert!(
        (got.0 - want.0).abs() < 1.0 && (got.1 - want.1).abs() < 1.0,
        "{mode}: expected x=({}, {}), got {:?}",
        want.0,
        want.1,
        got
    );
}

#[test]
fn flex_start_is_the_default() {
    assert_xs(item_xs(HTML, BASE), (0.0, 50.0), "flex-start");
}

#[test]
fn flex_end_packs_the_items_at_the_end() {
    let css = format!("{BASE}.c{{justify-content:flex-end}}");
    assert_xs(item_xs(HTML, &css), (200.0, 250.0), "flex-end");
}

#[test]
fn center_centres_the_items() {
    let css = format!("{BASE}.c{{justify-content:center}}");
    assert_xs(item_xs(HTML, &css), (100.0, 150.0), "center");
}

#[test]
fn space_between_pushes_the_items_to_the_edges() {
    let css = format!("{BASE}.c{{justify-content:space-between}}");
    assert_xs(item_xs(HTML, &css), (0.0, 250.0), "space-between");
}

#[test]
fn space_around_gives_half_a_share_at_the_edges() {
    let css = format!("{BASE}.c{{justify-content:space-around}}");
    // 200 / 2 = 100 per item, 50 on each side: [50]item[100]item[50].
    assert_xs(item_xs(HTML, &css), (50.0, 200.0), "space-around");
}

#[test]
fn space_evenly_gives_every_gap_the_same_size() {
    let css = format!("{BASE}.c{{justify-content:space-evenly}}");
    // 200 / 3 = 66.67 before, between and after.
    assert_xs(item_xs(HTML, &css), (200.0 / 3.0, 200.0 / 3.0 * 2.0 + 50.0), "space-evenly");
}

/// Column container: 200 px tall, two 25 px items. Free space is 150 px and the
/// items must be justified down the y axis, not across the x axis. The items
/// stretch to the container's 300 px width (default `align-items: stretch`), so a
/// horizontal move would be visible as a non-zero x.
const COLUMN: &str = ".c{display:flex;flex-direction:column;width:300px;height:200px}.i{width:50px;height:25px}";

/// The same column container, sized by `min-height` instead of `height`.
const COLUMN_MIN: &str = ".c{display:flex;flex-direction:column;width:300px;min-height:200px}.i{width:50px;height:25px}";

#[test]
fn column_flex_end_packs_the_items_at_the_bottom() {
    let css = format!("{COLUMN}.c{{justify-content:flex-end}}");
    assert_ys(item_ys(HTML, &css), (150.0, 175.0), "flex-end (column)");
}

#[test]
fn column_center_centres_the_items_vertically() {
    let css = format!("{COLUMN}.c{{justify-content:center}}");
    assert_ys(item_ys(HTML, &css), (75.0, 100.0), "center (column)");
}

#[test]
fn column_space_between_pushes_the_items_to_the_edges() {
    let css = format!("{COLUMN}.c{{justify-content:space-between}}");
    assert_ys(item_ys(HTML, &css), (0.0, 175.0), "space-between (column)");
}

#[test]
fn column_space_around_gives_half_a_share_at_the_edges() {
    let css = format!("{COLUMN}.c{{justify-content:space-around}}");
    // 150 / 2 = 75 per item, 37.5 above and below: [37.5]item[75]item[37.5].
    assert_ys(item_ys(HTML, &css), (37.5, 137.5), "space-around (column)");
}

#[test]
fn column_space_evenly_gives_every_gap_the_same_size() {
    let css = format!("{COLUMN}.c{{justify-content:space-evenly}}");
    // 150 / 3 = 50 before, between and after.
    assert_ys(item_ys(HTML, &css), (50.0, 125.0), "space-evenly (column)");
}

#[test]
fn column_min_height_justifies_the_items_vertically() {
    // The container has no `height`: `min-height` alone gives it the 200 px the
    // items are justified in, so the free space must come from there too.
    let css = format!("{COLUMN_MIN}.c{{justify-content:flex-end}}");
    let (doc, root) = layout(HTML, &css);
    let container = find(&root, "div", &doc).expect("flex container");
    assert_eq!(container.rect.height, 200.0, "min-height sizes the container");
    let ys = (
        container.children[0].rect.y - container.rect.y,
        container.children[1].rect.y - container.rect.y,
    );
    assert_ys(ys, (150.0, 175.0), "flex-end (column, min-height)");
}

#[test]
fn column_justification_never_moves_the_items_horizontally() {
    let start = item_xs(HTML, COLUMN);
    for mode in ["flex-end", "center", "space-between", "space-around", "space-evenly"] {
        let css = format!("{COLUMN}.c{{justify-content:{mode}}}");
        assert_xs(item_xs(HTML, &css), start, mode);
    }
}
