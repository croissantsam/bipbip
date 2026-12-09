//! `grid-column: span N`: an item covers N column tracks, so it is as wide as
//! those tracks and the following items are placed after it.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str, css: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet(&format!("body{{margin:0}}{css}"));
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn grid_of(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Grid {
        return Some(b);
    }
    b.children.iter().find_map(grid_of)
}

fn assert_near(got: f32, want: f32, what: &str) {
    assert!(
        (got - want).abs() < 0.5,
        "{what}: expected {want}, got {got}"
    );
}

const HTML: &str = "<div class='g'><div id='a'></div><div id='b'></div><div id='c'></div></div>";

#[test]
fn a_spanning_item_covers_its_tracks_and_the_column_gaps_between_them() {
    // Three 100 px tracks and 10 px gaps in a 320 px container: the spanning
    // item is 210 px wide, so `b` starts at the third track (x = 220) and `c`
    // wraps to the next row.
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:100px 100px 100px;width:320px;column-gap:10px}\
         .g > div{height:20px}#a{grid-column:span 2}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 210.0, "spanning item width");
    assert_near(grid.children[0].rect.x, 0.0, "spanning item x");
    assert_near(grid.children[1].rect.x, 220.0, "third track x");
    assert_near(grid.children[1].rect.width, 100.0, "single track width");
    assert_near(
        grid.children[2].rect.y - grid.rect.y,
        20.0,
        "the next free track is on a new row",
    );
    assert_near(grid.children[2].rect.x, 0.0, "new row starts at track 1");
}

#[test]
fn a_single_keyword_span_is_a_span_of_one() {
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:repeat(3,1fr);width:300px}\
         .g > div{height:20px}#b{grid-column:span}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[1].rect.width, 100.0, "one track");
    assert_near(grid.children[1].rect.x, 100.0, "second track x");
}

#[test]
fn a_bare_line_number_is_not_a_span() {
    // `grid-column: 2` names a start line, not an extent: the item stays one
    // track wide (its start line is not placed yet, so it lands in track 1).
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:repeat(3,100px);width:320px}\
         .g > div{height:20px}#a{grid-column:2}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 100.0, "one track, not two");
    assert_near(grid.children[1].rect.x, 100.0, "the next item takes track 2");
}

#[test]
fn a_spanning_item_that_does_not_fit_wraps_and_is_measured_across_its_tracks() {
    // The two-track `lead` leaves a single track on the first row, so `wide`
    // spans the whole next row. Its content must be measured at 210 px (two
    // 100 px tracks and their 10 px gap), not at the 100 px left on the first
    // row.
    let html = "<div class='g'><div class='lead'><div class='inner'></div></div>\
<div class='wide'><div class='inner'></div></div></div>";
    let root = layout(
        html,
        ".g{display:grid;grid-template-columns:repeat(3,100px);width:320px;column-gap:10px}\
         .lead,.wide{height:20px;grid-column:span 2}\
         .inner{width:100%;height:10px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    let wide = &grid.children[1];
    assert_near(wide.rect.x, 0.0, "the spanning item starts a new row");
    assert_near(wide.rect.y - grid.rect.y, 20.0, "below the first item");
    assert_near(wide.rect.width, 210.0, "two tracks and their gap");
    assert_near(
        wide.children[0].rect.width, 210.0,
        "its content is measured at the spanning width",
    );
}

#[test]
fn a_span_wider_than_the_grid_is_clamped_to_it() {
    // `span 5` in a three-column grid covers the whole row instead of running
    // past the container, and the next item starts a new row.
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:repeat(3,1fr);width:300px}\
         .g > div{height:20px}#a{grid-column:span 5}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 300.0, "all three tracks");
    assert_near(grid.children[1].rect.x, 0.0, "next item starts a new row");
    assert_near(
        grid.children[1].rect.y - grid.rect.y,
        20.0,
        "on the second row",
    );
}
