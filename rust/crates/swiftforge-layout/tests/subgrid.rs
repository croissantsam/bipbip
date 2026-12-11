//! `grid-template-columns: subgrid`: a grid item that covers parent columns
//! takes those columns instead of making its own, so its children line up with
//! the cells above them.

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

/// The subgrid box: the grid child of the first grid.
fn sub_of(grid: &LayoutBox) -> &LayoutBox {
    grid.children
        .iter()
        .find(|child| child.kind == BoxKind::Grid)
        .expect("a grid box inside the grid container")
}

fn assert_near(got: f32, want: f32, what: &str) {
    assert!(
        (got - want).abs() < 0.5,
        "{what}: expected {want}, got {got}"
    );
}

const HTML: &str = "<div class='g'>\
<div class='p1'></div><div class='p2'></div>\
<div class='s'><div class='c1'></div><div class='c2'></div></div>\
</div>";

#[test]
fn a_subgrid_reuses_the_parent_column_widths() {
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:100px 200px;width:300px}\
         .g > div{height:20px}\
         .s{display:grid;grid-template-columns:subgrid;grid-column:1 / 3}\
         .s > div{height:10px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    let sub = sub_of(grid);

    assert_near(grid.children[0].rect.width, 100.0, "the parent's first track");
    assert_near(grid.children[1].rect.width, 200.0, "the parent's second track");
    assert_near(sub.rect.width, 300.0, "the subgrid covers both tracks");

    assert_near(sub.children[0].rect.width, 100.0, "the subgrid's first column");
    assert_near(sub.children[1].rect.width, 200.0, "the subgrid's second column");
    assert_near(
        sub.children[1].rect.x - sub.rect.x,
        100.0,
        "the second column starts where the parent's second track starts",
    );
}

#[test]
fn a_subgrid_child_lines_up_with_the_parent_cell_above_it() {
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:120px 180px;width:300px}\
         .g > div{height:20px}\
         .s{display:grid;grid-template-columns:subgrid;grid-column:1 / 3}\
         .s > div{height:10px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    let sub = sub_of(grid);

    // `p1` and `p2` are the two cells of the first row; the subgrid is the whole
    // second row. Its children must sit on the same vertical boundaries.
    assert_near(sub.rect.x, grid.children[0].rect.x, "the subgrid starts with track 1");
    assert_near(
        sub.children[0].rect.x,
        grid.children[0].rect.x,
        "the subgrid's first child lines up with the first cell",
    );
    assert_near(
        sub.children[1].rect.x,
        grid.children[1].rect.x,
        "the subgrid's second child lines up with the second cell",
    );
}

#[test]
fn a_subgrid_inherits_the_parent_column_gap() {
    let root = layout(
        HTML,
        ".g{display:grid;grid-template-columns:100px 200px;width:320px;column-gap:20px}\
         .g > div{height:20px}\
         .s{display:grid;grid-template-columns:subgrid;grid-column:1 / 3}\
         .s > div{height:10px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    let sub = sub_of(grid);

    assert_near(sub.rect.width, 320.0, "two tracks and the gap between them");
    assert_near(
        sub.children[1].rect.x - sub.rect.x,
        120.0,
        "the second column starts after the first track and the gap",
    );
    assert_near(sub.children[1].rect.width, 200.0, "the second track keeps its width");
}

#[test]
fn a_plain_grid_still_makes_its_own_tracks() {
    // No `subgrid`: the parent's tracks are the only thing that changes the
    // children's widths, and the third item wraps to the next row.
    let root = layout(
        "<div class='g'><div id='a'></div><div id='b'></div><div id='c'></div></div>",
        ".g{display:grid;grid-template-columns:100px 200px;width:300px}\
         .g > div{height:20px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 100.0, "first track");
    assert_near(grid.children[1].rect.width, 200.0, "second track");
    assert_near(grid.children[2].rect.width, 100.0, "the third item takes track 1 again");
    assert_near(
        grid.children[2].rect.y - grid.rect.y,
        20.0,
        "and it sits on the next row",
    );
}
