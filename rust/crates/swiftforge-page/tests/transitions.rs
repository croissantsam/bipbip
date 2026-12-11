//! CSS transitions reach the pixels: the page paints an intermediate colour
//! while a property moves, then the target colour.
//!
//! The clock is pinned, so the test states the instants it renders instead of
//! waiting for real time.

use swiftforge_css::set_anim_time_override;
use swiftforge_page::{InteractivePage, Viewport};

/// A 100x100 red box with a 400 ms background transition.
fn page() -> InteractivePage {
    set_anim_time_override(Some(0.0));
    let mut page = InteractivePage::new(
        "<div class='box'></div>",
        Viewport {
            width: 200.0,
            height: 200.0,
        },
    );
    page.add_author_css(
        "body{margin:0} \
         .box{width: 100px; height: 100px; background-color: rgb(255, 0, 0); \
         transition: background-color 400ms linear}",
    );
    page.render();
    page
}

fn pixel(page: &InteractivePage, x: usize, y: usize) -> (u8, u8, u8) {
    let canvas = page.canvas().expect("canvas");
    let i = (y * canvas.width + x) * 4;
    (canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2])
}

#[test]
fn a_transition_shows_an_intermediate_colour_then_its_target() {
    let mut page = page();
    assert_eq!(
        pixel(&page, 50, 50),
        (255, 0, 0),
        "the box starts red"
    );

    // A later rule wins by source order, so this is the change a hover makes.
    page.add_author_css(".box{background-color: rgb(0, 0, 255)}");
    set_anim_time_override(Some(0.0));
    page.render();
    assert_eq!(
        pixel(&page, 50, 50),
        (255, 0, 0),
        "the frame the change lands on still shows the old colour"
    );

    set_anim_time_override(Some(200.0));
    page.render();
    let (r, g, b) = pixel(&page, 50, 50);
    assert_eq!(g, 0, "green never moves: ({r}, {g}, {b})");
    assert!(
        (100..=160).contains(&r) && (100..=160).contains(&b),
        "half the duration paints half the change: ({r}, {g}, {b})"
    );

    set_anim_time_override(Some(1000.0));
    page.render();
    assert_eq!(
        pixel(&page, 50, 50),
        (0, 0, 255),
        "after the duration the box is its target colour"
    );
    set_anim_time_override(None);
}
