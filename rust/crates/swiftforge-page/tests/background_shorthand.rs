//! `background: #ff0000` must paint. It used to paint nothing while
//! `background-color` worked, which real pages rely on both of.

use swiftforge_page::{InteractivePage, Viewport};

fn painted(html: &str) -> (usize, usize) {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 120.0,
            height: 90.0,
        },
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let red = canvas
        .pixels
        .chunks_exact(4)
        .filter(|p| p[0] > 150 && p[1] < 90 && p[2] < 90)
        .count();
    (red, canvas.width * canvas.height)
}

#[test]
fn shorthand_background_paints_a_hex_colour() {
    let (red, total) = painted(
        "<html><head><style>div.box { width: 100px; height: 60px; background: #ff0000; }\
         </style></head><body><div class='box'></div></body></html>",
    );
    assert!(red > 3000, "shorthand background painted {red} of {total} px");
}

#[test]
fn shorthand_background_survives_other_layers() {
    // A URL layer before the colour must not hide the colour.
    let (red, total) = painted(
        "<html><head><style>div.box { width: 100px; height: 60px; \
         background: url(missing.png) no-repeat #ff0000; }\
         </style></head><body><div class='box'></div></body></html>",
    );
    assert!(red > 3000, "layered shorthand painted {red} of {total} px");
}

#[test]
fn background_color_still_wins_as_a_longhand() {
    let (red, total) = painted(
        "<html><head><style>div.box { width: 100px; height: 60px; \
         background: #00ff00; background-color: #ff0000; }\
         </style></head><body><div class='box'></div></body></html>",
    );
    assert!(red > 3000, "background-color should win, painted {red} of {total} px");
}
