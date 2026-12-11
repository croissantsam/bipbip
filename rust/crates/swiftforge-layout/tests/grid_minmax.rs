//! `minmax(min, max)` tracks: a track never drops below its minimum and never
//! passes a fixed maximum, and the rest of the free space goes to the `fr`
//! tracks beside it.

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
fn minmax_takes_at_least_its_minimum_and_at_most_its_maximum() {
    // In 300 px, `minmax(80px, 100px)` stops at its maximum and the `1fr` track
    // takes the remaining 200 px; the second item therefore starts at 100.
    let root = layout(
        "<div class='g'><div></div><div></div></div>",
        ".g{display:grid;width:300px;\
         grid-template-columns:minmax(80px,100px) 1fr}.g > div{height:20px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 100.0, "the track stops at its max");
    assert_near(grid.children[1].rect.x, 100.0, "the fr track starts after it");
    assert_near(grid.children[1].rect.width, 200.0, "the fr track takes the rest");
}

#[test]
fn minmax_keeps_its_minimum_when_the_container_is_too_narrow() {
    // Two `minmax(80px, 1fr)` tracks in 100 px: each gets its 80 px minimum and
    // the grid overflows by 60 px rather than shrinking below the minimum.
    let root = layout(
        "<div class='g'><div></div><div></div></div>",
        ".g{display:grid;width:100px;\
         grid-template-columns:minmax(80px,1fr) minmax(80px,1fr)}.g > div{height:20px}",
    );
    let grid = grid_of(&root).expect("the grid container");
    assert_near(grid.children[0].rect.width, 80.0, "the first minimum");
    assert_near(grid.children[1].rect.x, 80.0, "the second starts after it");
    assert_near(grid.children[1].rect.width, 80.0, "the second minimum");
}
