//! `float: left` reaches the pixels: the floated box paints at the left edge,
//! the block after it takes the room beside it, and the block under it takes the
//! whole width back.

use swiftforge_page::{InteractivePage, Viewport};

/// A 300x200 page: a red 100x40 box, a green block after it, a blue block under
/// it. `float` is the declaration under test.
fn page(float: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        "<div class='box'>\
           <div class='floating'></div>\
           <div class='beside'></div>\
           <div class='under'></div>\
         </div>",
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    );
    page.add_author_css(&format!(
        "body{{margin:0}} \
         .box{{width:300px; background-color:rgb(255,255,255)}} \
         .floating{{{float}; width:100px; height:40px; background-color:rgb(255,0,0)}} \
         .beside{{height:40px; background-color:rgb(0,200,0)}} \
         .under{{height:20px; background-color:rgb(0,0,255)}}"
    ));
    page.render();
    page
}

fn pixel(page: &InteractivePage, x: usize, y: usize) -> (u8, u8, u8) {
    let canvas = page.canvas().expect("canvas");
    let i = (y * canvas.width + x) * 4;
    (canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2])
}

const RED: (u8, u8, u8) = (255, 0, 0);
const GREEN: (u8, u8, u8) = (0, 200, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const WHITE: (u8, u8, u8) = (255, 255, 255);

#[test]
fn a_left_float_paints_beside_the_block_after_it() {
    let page = page("float: left");
    assert_eq!(
        pixel(&page, 50, 20),
        RED,
        "the float paints at the left edge, 100 px wide and 40 px tall"
    );
    assert_eq!(
        pixel(&page, 150, 20),
        GREEN,
        "the block after it paints the room beside the float, on the same rows"
    );
    assert_eq!(
        pixel(&page, 250, 20),
        GREEN,
        "all the way to the block's right edge: the float narrowed it, not moved it"
    );
    assert_eq!(
        pixel(&page, 10, 20),
        RED,
        "and nothing of the following block shows through on the float's own rows"
    );
    assert_eq!(
        pixel(&page, 50, 50),
        BLUE,
        "the block under the float takes the left edge back"
    );
    assert_eq!(pixel(&page, 250, 50), BLUE, "and the whole width there");
}

/// The control: the same page without a float must paint the other way. Without
/// it, this test would pass on a page that never floats anything.
#[test]
fn float_none_paints_the_block_after_it_on_the_next_line() {
    let page = page("float: none");
    assert_eq!(pixel(&page, 50, 20), RED, "the box keeps its own left edge");
    assert_eq!(
        pixel(&page, 150, 20),
        WHITE,
        "nothing paints beside it: the following block starts below"
    );
    assert_eq!(
        pixel(&page, 50, 50),
        GREEN,
        "the block after it starts under the box, at the left edge"
    );
    assert_eq!(pixel(&page, 250, 50), GREEN, "and spans the whole width");
}
