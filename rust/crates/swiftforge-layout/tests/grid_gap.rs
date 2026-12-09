//! Grid item gaps: `column-gap` spaces the tracks apart, `row-gap` (falling back
//! to the bare `gap` shorthand) spaces the rows apart.
//!
//! Two 100 px columns and three 20 px items: `a` and `b` share the first row at
//! x = 0 and x = 120, `c` starts the second row.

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

const HTML: &str = "<div class='g'><div></div><div></div><div></div></div>";

fn assert_near(got: f32, want: f32, what: &str) {
    assert!(
        (got - want).abs() < 0.5,
        "{what}: expected {want}, got {got}"
    );
}

#[test]
fn column_gap_spaces_the_tracks_apart() {
    let css = ".g{display:grid;grid-template-columns:100px 100px;width:300px;column-gap:20px}\
               .g > div{height:20px}";
    let root = layout(HTML, css);
    let grid = grid_of(&root).expect("the grid container");
    assert_eq!(grid.children.len(), 3, "three items");
    assert_near(grid.children[0].rect.x, 0.0, "first item x");
    assert_near(grid.children[1].rect.x, 120.0, "second item x");
    assert_near(
        grid.children[2].rect.x,
        0.0,
        "the third item starts the next row",
    );
}

#[test]
fn row_gap_spaces_the_rows_apart() {
    let css = ".g{display:grid;grid-template-columns:100px 100px;width:300px;row-gap:10px}\
               .g > div{height:20px}";
    let root = layout(HTML, css);
    let grid = grid_of(&root).expect("the grid container");
    assert_near(
        grid.children[0].rect.y - grid.rect.y,
        0.0,
        "first row y",
    );
    assert_near(
        grid.children[2].rect.y - grid.rect.y,
        30.0,
        "second row sits 20 px + 10 px below",
    );
}

#[test]
fn column_gap_alone_leaves_no_vertical_space() {
    // `row-gap` defaults to 0: a bare `column-gap` must not leak into the rows.
    let css = ".g{display:grid;grid-template-columns:100px 100px;width:300px;column-gap:20px}\
               .g > div{height:20px}";
    let root = layout(HTML, css);
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[1].rect.x, 120.0, "column gap still applied");
    assert_near(
        grid.children[2].rect.y - grid.rect.y,
        20.0,
        "the second row follows the first one with no gap",
    );
}

#[test]
fn the_gap_shorthand_sets_both() {
    let css = ".g{display:grid;grid-template-columns:100px 100px;width:300px;gap:20px}\
               .g > div{height:20px}";
    let root = layout(HTML, css);
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[1].rect.x, 120.0, "column gap from `gap`");
    assert_near(
        grid.children[2].rect.y - grid.rect.y,
        40.0,
        "row gap from `gap`",
    );
}
