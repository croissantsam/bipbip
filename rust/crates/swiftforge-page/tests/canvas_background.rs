//! The root element's background paints the canvas, not only its own box.
//!
//! Browsers propagate `html`'s background (or `body`'s when `html` has none) to
//! the whole viewport. Speedometer relies on it: its `body` box can be shorter
//! than the window, and its dark background still fills the page.

use swiftforge_page::{InteractivePage, Viewport};

fn pixel(html: &str, x: usize, y: usize) -> [u8; 4] {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 200.0,
            height: 150.0,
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

/// A body background must cover the canvas even when the body box is empty
/// (its only child is absolutely positioned), which is the case on a benchmark
/// page whose content is positioned.
#[test]
fn a_body_background_paints_the_whole_canvas() {
    let html = "<html><head><style>body { margin: 0; background: #123456; }\
                </style></head><body>\
                <div style='position: absolute; top: 0; width: 10px; height: 10px'></div>\
                </body></html>";
    assert_eq!(pixel(html, 0, 0), [0x12, 0x34, 0x56, 255]);
    assert_eq!(pixel(html, 100, 100), [0x12, 0x34, 0x56, 255]);
}

/// CSS gives the root element's background priority: `body`'s only paints when
/// `html` has none.
#[test]
fn the_root_background_wins_over_the_body() {
    let html = "<html style='background: #ff0000'>\
                <body style='margin: 0; background: #00ff00'>x</body></html>";
    assert_eq!(pixel(html, 100, 100), [255, 0, 0, 255]);
}
