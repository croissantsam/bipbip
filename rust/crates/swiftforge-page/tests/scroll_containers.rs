//! A scroll container scrolls its own content, and the page does not move.
//!
//! Why: `overflow: auto` was recorded and never scrolled, so a page with an
//! inner scroller (a chat log, a code pane) could only be read by scrolling the
//! whole document, which takes the rest of the page with it. These drive the
//! real paint path and read pixels, so a scroll that only moves a field the
//! test could not see would fail.

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

/// A 100x100 box that scrolls its own 300 px of content, and a green block
/// below it: the block is what proves the document did not move.
const PAGE: &str = "<div style='overflow: auto; width: 100px; height: 100px'>\
<div style='height: 50px; background: #ff0000'></div>\
<div style='height: 50px; background: #0000ff'></div>\
<div style='height: 200px; background: #ffff00'></div></div>\
<div style='height: 40px; background: #00ff00'></div>";

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn page() -> InteractivePage {
    let mut page = InteractivePage::new(
        PAGE,
        Viewport {
            width: 200.0,
            height: 300.0,
        },
    );
    // The UA sheet gives `body` its 8px margin, as Chrome does; the fixture
    // measures from the viewport edge.
    page.add_author_css("body{margin:0}");
    page.render();
    page
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

#[test]
fn a_short_box_scrolls_only_its_own_overflow() {
    let mut page = page();
    {
        let canvas = page.canvas().expect("canvas");
        assert_eq!(pixel(canvas, 50, 20), RED, "the content starts at the top");
        assert_eq!(pixel(canvas, 50, 70), BLUE, "and continues below it");
        assert_eq!(pixel(canvas, 50, 120), GREEN, "the block after the box");
        assert_eq!(pixel(canvas, 150, 50), WHITE, "nothing paints beside the box");
        assert_eq!(page.scroll_y(), 0.0);
    }

    assert!(
        page.scroll_container_at(50.0, 50.0, 0.0, 50.0),
        "the box under the point takes the scroll"
    );
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 50, 20),
        BLUE,
        "50 px of scroll inside the box puts the blue block at its top"
    );
    assert_eq!(pixel(canvas, 50, 70), YELLOW, "and the yellow one below it");
    assert_eq!(
        pixel(canvas, 50, 99),
        YELLOW,
        "the content the box cannot hold is cut at its edge"
    );
    assert_eq!(
        pixel(canvas, 50, 101),
        GREEN,
        "the block after the box is exactly where it was: the page did not move"
    );
    assert_eq!(
        page.scroll_y(),
        0.0,
        "a container scroll is not a document scroll"
    );
}

#[test]
fn the_offset_stops_at_the_boxs_own_extent() {
    let mut page = page();
    assert!(
        page.scroll_container_at(50.0, 50.0, 0.0, 10_000.0),
        "1000 px asked, the box has 200 px to give"
    );
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 50, 20),
        YELLOW,
        "the last 100 px of the content fill the box, so the offset stopped at 200"
    );
    assert!(
        !page.scroll_container_at(50.0, 50.0, 0.0, 10.0),
        "nothing is left below, so the box does not take the scroll"
    );
}

/// A link at the top of the container, and one below it: scrolling the first
/// one out of the box must also move it out of the hit test, or a click would
/// follow a link the user cannot see.
const LINKS: &str = "<div style='overflow: auto; width: 100px; height: 100px'>\
<a href='/one' style='display: block; height: 30px; background: #ff0000'></a>\
<div style='height: 270px; background: #0000ff'></div></div>\
<a href='/two' style='display: block; height: 20px; background: #00ff00'></a>";

#[test]
fn a_click_after_a_scroll_lands_on_what_is_on_screen() {
    let mut page = InteractivePage::new(
        LINKS,
        Viewport {
            width: 200.0,
            height: 300.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    assert_eq!(
        page.click_at(50.0, 10.0),
        Some("/one".to_string()),
        "the link is at the top of the box before any scroll"
    );
    assert!(page.scroll_container_at(50.0, 50.0, 0.0, 50.0));
    assert_eq!(
        page.click_at(50.0, 10.0),
        None,
        "the link scrolled out of the box, so it is not under the point any more"
    );
    assert_eq!(
        page.click_at(50.0, 110.0),
        Some("/two".to_string()),
        "and the link below the box did not move"
    );
}

/// A tall page with one inner scroller: a wheel must pick the box under it.
const WHEEL: &str = "<div id='box' style='overflow: auto; width: 100px; height: 100px'>\
<div style='height: 100px; background: #ff0000'></div>\
<div style='height: 100px; background: #0000ff'></div>\
<div style='height: 200px; background: #ffff00'></div></div>\
<div style='height: 900px; background: #00ff00'></div>";

#[test]
fn a_wheel_over_a_container_scrolls_only_the_container() {
    let mut page = InteractivePage::new(
        WHEEL,
        Viewport {
            width: 200.0,
            height: 300.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    let node = {
        let dom = page.dom();
        let doc = dom.borrow();
        doc.descendants(doc.root())
            .into_iter()
            .find(|id| doc.node(*id).attributes().get("id") == Some("box"))
            .expect("the scroll box")
    };

    // A wheel over the box scrolls the box, and the page stays where it is.
    assert!(
        page.wheel(50.0, 50.0, 0.0, 60.0),
        "the box under the point takes the wheel"
    );
    assert_eq!(page.scroll_y(), 0.0, "the document did not move");
    assert_eq!(
        page.scroll_offset(node.0),
        (0.0, 60.0),
        "the box scrolled by the wheel's distance"
    );
    {
        let canvas = page.canvas().expect("canvas");
        assert_eq!(pixel(canvas, 50, 20), RED, "60 px in, the red block still fills the top");
        assert_eq!(pixel(canvas, 50, 45), BLUE, "and the blue block follows it");
        assert_eq!(
            pixel(canvas, 150, 50),
            WHITE,
            "nothing paints beside the box"
        );
    }

    // A wheel beside the box scrolls the document instead, and leaves the box
    // where it was.
    assert!(
        page.wheel(150.0, 200.0, 0.0, 100.0),
        "a point outside the box scrolls the page"
    );
    assert_eq!(page.scroll_y(), 100.0, "the document took the wheel");
    assert_eq!(
        page.scroll_offset(node.0),
        (0.0, 60.0),
        "the box kept its own offset"
    );
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 50, 20),
        GREEN,
        "the whole box scrolled off the top with the page, so only the block below it is left"
    );
}

#[test]
fn a_wheel_at_the_end_of_a_container_scrolls_the_page() {
    let mut page = InteractivePage::new(
        WHEEL,
        Viewport {
            width: 200.0,
            height: 300.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    // Park the box at its end (200 px of overflow), then ask for more.
    assert!(page.scroll_container_at(50.0, 50.0, 0.0, 10_000.0));
    assert!(
        page.wheel(50.0, 50.0, 0.0, 40.0),
        "a box with nothing left hands the wheel to the page"
    );
    assert_eq!(page.scroll_y(), 40.0);
}

#[test]
fn a_point_outside_the_container_scrolls_nothing() {
    let mut page = page();
    let before = page.canvas().expect("canvas").pixels.clone();
    assert!(
        !page.scroll_container_at(150.0, 50.0, 0.0, 50.0),
        "x = 150 is outside the 100 px box"
    );
    assert_eq!(
        page.canvas().expect("canvas").pixels,
        before,
        "a scroll that no box took must leave the frame alone"
    );
}
