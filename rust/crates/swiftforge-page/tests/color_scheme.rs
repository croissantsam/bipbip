//! `prefers-color-scheme` must follow the host's theme. A page that ships a
//! dark variant gets it from the cascade, and script sees the same answer.

use swiftforge_page::{InteractivePage, Viewport};

const PAGE: &str = "<html><head><style>\
     div.box { width: 120px; height: 90px; background: #ffffff; }\
     @media (prefers-color-scheme: dark) { div.box { background: #101010; } }\
     </style></head><body style='margin:0'><div class='box'></div></body></html>";

fn page() -> InteractivePage {
    InteractivePage::new(
        PAGE,
        Viewport {
            width: 120.0,
            height: 90.0,
        },
    )
}

fn first_pixel(page: &InteractivePage) -> [u8; 4] {
    let canvas = page.canvas().expect("canvas");
    [
        canvas.pixels[0],
        canvas.pixels[1],
        canvas.pixels[2],
        canvas.pixels[3],
    ]
}

/// A host that reports a dark system must paint the page's dark variant, and a
/// later switch back must repaint the light one.
#[test]
fn a_dark_scheme_selects_the_dark_media_query() {
    let mut p = page();
    p.render();
    assert_eq!(first_pixel(&p), [255, 255, 255, 255]);

    p.set_prefers_dark(true);
    p.render();
    assert_eq!(first_pixel(&p), [16, 16, 16, 255]);

    p.set_prefers_dark(false);
    p.render();
    assert_eq!(first_pixel(&p), [255, 255, 255, 255]);
}

/// `matchMedia` is the script-side check pages use to pick a theme, so it must
/// answer from the same context the cascade used, not a fixed `false`.
#[test]
fn match_media_reports_the_scheme_the_host_named() {
    let mut p = page();
    p.set_prefers_dark(true);
    let dark = p
        .run_script("matchMedia('(prefers-color-scheme: dark)').matches")
        .unwrap();
    assert_eq!(dark.to_string(), "true");
    let light = p
        .run_script("matchMedia('(prefers-color-scheme: light)').matches")
        .unwrap();
    assert_eq!(light.to_string(), "false");

    p.set_prefers_dark(false);
    let light = p
        .run_script("matchMedia('(prefers-color-scheme: light)').matches")
        .unwrap();
    assert_eq!(light.to_string(), "true");
}

/// The query is evaluated, not echoed: a width feature answers for the viewport
/// the page was laid out in.
#[test]
fn match_media_evaluates_a_width_feature() {
    let mut p = page();
    let wide = p
        .run_script("matchMedia('(min-width: 100px)').matches")
        .unwrap();
    assert_eq!(wide.to_string(), "true");
    let narrow = p
        .run_script("matchMedia('(min-width: 500px)').matches")
        .unwrap();
    assert_eq!(narrow.to_string(), "false");
}
