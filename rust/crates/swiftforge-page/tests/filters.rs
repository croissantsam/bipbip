#![cfg(target_os = "macos")]
//! `filter: blur()` on a box softens its own background edge. The pixels across
//! that edge show a ramp instead of a step.

use swiftforge_page::{InteractivePage, Viewport};

/// Red coverage per pixel: red over white leaves `g = 255 · (1 − coverage)`.
struct Page {
    width: usize,
    pixels: Vec<u8>,
    coverage: Vec<f32>,
}

impl Page {
    fn of(html: &str) -> Page {
        let mut page = InteractivePage::new(
            html,
            Viewport {
                width: 400.0,
                height: 400.0,
            },
        );
        page.add_author_css("body{margin:0}");
        page.render();
        let canvas = page.canvas().expect("canvas");
        Page {
            width: canvas.width as usize,
            pixels: canvas.pixels.clone(),
            coverage: canvas
                .pixels
                .chunks_exact(4)
                .map(|px| {
                    if px[0] == 255 {
                        (255 - px[1]) as f32 / 255.0
                    } else {
                        0.0
                    }
                })
                .collect(),
        }
    }

    fn at(&self, x: usize, y: usize) -> f32 {
        self.coverage[y * self.width + x]
    }

    /// Pixels along `y` that are neither empty nor solid: a soft edge's width.
    fn blended_on_row(&self, y: usize, from: usize, to: usize) -> usize {
        (from..to).filter(|x| (0.05..0.95).contains(&self.at(*x, y))).count()
    }

    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let i = (y * self.width + x) * 4;
        (self.pixels[i], self.pixels[i + 1], self.pixels[i + 2])
    }

    fn is_white(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r > 230 && g > 230 && b > 230
    }

    fn is_black(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r < 60 && g < 60 && b < 60
    }

    /// A pixel between white and black: the ink of a soft edge.
    fn is_grey(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r > 60 && r < 230 && g.abs_diff(r) < 12 && b.abs_diff(r) < 12
    }
}

/// A 100x100 red box at (100, 100) — `margin: 100px`.
fn box_with(style: &str) -> Page {
    Page::of(&format!(
        "<div style='width: 100px; height: 100px; margin: 100px; background: #ff0000; {style}'></div>"
    ))
}

#[test]
fn a_blur_softens_the_edge_of_a_box() {
    let sharp = box_with("");
    let blurred = box_with("filter: blur(10px)");

    // The sharp box steps from empty to solid between x=99 and x=100.
    assert_eq!(sharp.at(96, 150), 0.0, "no ink left of a sharp edge");
    assert_eq!(sharp.at(103, 150), 1.0, "solid ink right of it");
    assert_eq!(
        sharp.blended_on_row(150, 80, 120),
        0,
        "a sharp edge has no blend band"
    );

    // The blurred one ramps across the edge, outside the box as well as inside.
    let outside = blurred.at(96, 150);
    let inside = blurred.at(103, 150);
    assert!(
        (0.05..0.4).contains(&outside),
        "the blur reaches outside the box: {outside}"
    );
    assert!(
        (0.6..0.95).contains(&inside),
        "and fades in inside it: {inside}"
    );
    assert!(
        blurred.blended_on_row(150, 80, 120) >= 6,
        "the edge is a ramp, not a step: {} blended pixels",
        blurred.blended_on_row(150, 80, 120)
    );

    // Far from the edge the box is still solid, and well away it is still empty.
    assert_eq!(blurred.at(150, 150), 1.0, "the middle stays opaque");
    assert_eq!(blurred.at(85, 150), 0.0, "the blur has a finite reach");
}

#[test]
fn a_blur_softens_the_border_too() {
    let style = "border: 10px solid #000000; background: #ffffff";
    let sharp = box_with(style);
    let blurred = box_with(&format!("{style}; filter: blur(10px)"));

    assert!(sharp.is_white(96, 150), "the sharp ring starts at x=100");
    assert!(sharp.is_black(104, 150), "and is solid across its width");
    assert!(sharp.is_white(111, 150), "and stops at x=110");

    assert!(
        blurred.is_grey(96, 150),
        "the blurred ring fades in outside the box: {:?}",
        blurred.rgb(96, 150)
    );
    assert!(
        blurred.is_black(104, 150),
        "its middle stays solid: {:?}",
        blurred.rgb(104, 150)
    );
    assert!(
        blurred.is_grey(111, 150),
        "and it fades out towards the padding box: {:?}",
        blurred.rgb(111, 150)
    );
}

#[test]
fn brightness_scales_every_colour_the_box_paints() {
    let page = box_with("filter: brightness(50%)");
    assert_eq!(
        page.rgb(150, 150),
        (128, 0, 0),
        "red at half brightness: each channel is multiplied, not replaced"
    );
}

#[test]
fn grayscale_mixes_the_hue_out_of_the_box() {
    let page = box_with("filter: grayscale(100%)");
    let (r, g, b) = page.rgb(150, 150);
    assert_eq!(r, g, "every channel holds the same value");
    assert_eq!(g, b);
    assert_eq!(
        r, 54,
        "red's luminance under the Rec. 709 weights: 0.2126 × 255 ≈ 54"
    );
}

#[test]
fn filter_opacity_fades_the_box_but_leaves_the_page_under_it() {
    let page = box_with("filter: opacity(50%)");
    let (r, g, b) = page.rgb(150, 150);
    assert_eq!(r, 255, "the red channel is the page's white behind it");
    assert!(
        (120..=136).contains(&g) && g == b,
        "half the red shows through the white: {:?}",
        (r, g, b)
    );
}

#[test]
fn a_blur_softens_the_gradient_too() {
    // A gradient whose stops are both red: the shape is the same as a fill, so
    // the red-coverage measure reads it, and only the gradient path can paint it.
    let style = "background: linear-gradient(#ff0000, #ff0000)";
    let sharp = box_with(style);
    let blurred = box_with(&format!("{style}; filter: blur(10px)"));

    assert_eq!(sharp.at(96, 150), 0.0, "the sharp gradient starts at x=100");
    assert_eq!(sharp.blended_on_row(150, 80, 120), 0, "with no blend band");
    assert!(
        (0.05..0.4).contains(&blurred.at(96, 150)),
        "the blurred gradient fades in outside the box: {}",
        blurred.at(96, 150)
    );
    assert_eq!(blurred.at(150, 150), 1.0, "and stays solid in the middle");
    assert!(
        blurred.blended_on_row(150, 80, 120) >= 6,
        "its edge is a ramp: {} blended pixels",
        blurred.blended_on_row(150, 80, 120)
    );
}
