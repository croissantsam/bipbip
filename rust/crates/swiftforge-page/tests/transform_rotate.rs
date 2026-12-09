//! `transform: rotate()` turns a box about its `transform-origin`. Layout keeps
//! the box in its flow slot — a transform never moves anything else — and the
//! pixels follow the turn.

use swiftforge_page::{InteractivePage, Viewport};

fn pixel(html: &str, x: usize, y: usize) -> [u8; 4] {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// A 40x20 red box at (100, 100), optionally transformed.
fn box_html(transform: &str) -> String {
    format!(
        "<html><body style='margin: 0'>\
         <div style='position: absolute; left: 100px; top: 100px; \
         width: 40px; height: 20px; background: #ff0000{transform}'></div>\
         </body></html>"
    )
}

#[test]
fn a_quarter_turn_swings_the_box_around_its_centre() {
    // The untransformed box covers x 100..140, y 100..120.
    assert_eq!(pixel(&box_html(""), 105, 110), RED, "the plain box");
    assert_eq!(pixel(&box_html(""), 120, 95), WHITE, "above the plain box");

    // A quarter turn about the centre (120, 110) swaps its axes: 20 wide and
    // 40 tall, so the point above the centre is covered and the one left of it
    // is not.
    let turned = box_html("; transform: rotate(90deg)");
    assert_eq!(pixel(&turned, 120, 95), RED, "above the centre is inside now");
    assert_eq!(pixel(&turned, 105, 110), WHITE, "left of the centre is outside now");
}

#[test]
fn transform_origin_moves_the_pivot() {
    let html = box_html("; transform: rotate(90deg); transform-origin: 0 0");
    // Turned about its own top-left corner at (100, 100), the box lands on
    // x 80..100, y 100..140.
    assert_eq!(pixel(&html, 95, 130), RED, "left of and below the pivot");
    assert_eq!(pixel(&html, 120, 110), WHITE, "the old centre is empty");
}

#[test]
fn a_rotated_text_run_carries_its_angle() {
    // The shell shapes text with CoreText, so the engine has to tell it how far
    // to turn the run it draws.
    let mut page = InteractivePage::new(
        "<html><body style='margin: 0'>\
         <div style='transform: rotate(-90deg)'><span>3.1</span></div>\
         </body></html>",
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();
    let json = page.text_runs_json();
    assert!(
        json.contains("\"rot\""),
        "the run must carry its angle to the host: {json}"
    );
}
