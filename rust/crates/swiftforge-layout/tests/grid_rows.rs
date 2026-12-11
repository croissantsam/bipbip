//! `grid-template-rows`: an explicit row height sets where the next row starts,
//! instead of every row growing to the tallest item it holds.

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
fn an_explicit_row_height_sets_the_second_rows_y() {
    // Two 20 px items in rows declared 50 px and 30 px: the second item starts
    // at 50, not at 20 (where the first item ends), and the container is 80 px
    // tall rather than the 40 px its content needs.
    let root = layout(
        "<div class='g'><div></div><div></div></div>",
        ".g{display:grid;width:100px;grid-template-columns:100px;\
         grid-template-rows:50px 30px}.g > div{height:20px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.y - grid.rect.y, 0.0, "first row y");
    assert_near(
        grid.children[1].rect.y - grid.rect.y,
        50.0,
        "the second row starts at the first row's declared height",
    );
    assert_near(grid.rect.height, 80.0, "the declared rows set the height");
}

#[test]
fn a_row_gap_is_counted_between_declared_rows() {
    let root = layout(
        "<div class='g'><div></div><div></div></div>",
        ".g{display:grid;width:100px;grid-template-columns:100px;\
         grid-template-rows:50px 30px;row-gap:10px}.g > div{height:20px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(
        grid.children[1].rect.y - grid.rect.y,
        60.0,
        "50 px row, 10 px gap, then the second row",
    );
    assert_near(grid.rect.height, 90.0, "both rows and the gap");
}
