//! `grid-template-areas` and `grid-area`: a named area is a rectangle of cells,
//! and the item that names it sits in those cells instead of the next free one.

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

#[test]
fn a_named_area_places_its_item_in_the_named_cells() {
    // `head` covers both columns of the first row, `side` and `main` share the
    // second. Source order (head, side, main) is not the visual order: `main`
    // is placed by its area, not by auto-placement.
    let html = "<div class='g'><div id='head'></div><div id='side'></div><div id='main'></div></div>";
    let css = ".g{display:grid;width:300px;grid-template-columns:100px 200px;\
               grid-template-rows:40px 60px;\
               grid-template-areas:\"head head\" \"side main\"}\
               .g > div{height:20px}#head{grid-area:head}#side{grid-area:side}#main{grid-area:main}";
    let root = layout(html, css);
    let grid = grid_of(&root).expect("the grid container");
    let head = &grid.children[0];
    let side = &grid.children[1];
    let main = &grid.children[2];

    assert_near(head.rect.width, 300.0, "head covers both columns");
    assert_near(head.rect.x, 0.0, "head starts at the first column");
    assert_near(head.rect.y - grid.rect.y, 0.0, "head is the first row");

    assert_near(side.rect.x, 0.0, "side is the first column");
    assert_near(side.rect.y - grid.rect.y, 40.0, "side is the second row");

    assert_near(main.rect.x, 100.0, "main is the second column");
    assert_near(main.rect.y - grid.rect.y, 40.0, "main is the second row");
    assert_near(main.rect.width, 200.0, "main keeps its own column width");

    assert_near(grid.rect.height, 100.0, "the rows set the container height");
}

#[test]
fn a_dot_in_the_template_is_an_empty_cell_that_auto_placement_skips() {
    let html = "<div class='g'><div id='a'></div><div id='b'></div><div id='c'></div></div>";
    let css = ".g{display:grid;width:200px;grid-template-columns:100px 100px;\
               grid-template-areas:\"a .\" \". b\"}\
               .g > div{height:20px}#a{grid-area:a}#c{grid-area:b}";
    let root = layout(html, css);
    let grid = grid_of(&root).expect("the grid container");
    // `a` is at (row 0, column 0), `b` at (row 1, column 1). The unplaced item
    // takes the first free cell, which is (row 0, column 1).
    assert_near(grid.children[0].rect.x, 0.0, "a is in the first cell");
    assert_near(grid.children[1].rect.x, 100.0, "the auto item fills the first hole");
    assert_near(grid.children[1].rect.y - grid.rect.y, 0.0, "the hole is on row 0");
    assert_near(grid.children[2].rect.x, 100.0, "b is in the fourth cell");
    assert_near(grid.children[2].rect.y - grid.rect.y, 20.0, "b is on row 1");
}
