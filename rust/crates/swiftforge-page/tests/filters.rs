#![cfg(target_os = "macos")]
//! `filter: blur()` on a box softens its own background edge. The pixels across
//! that edge show a ramp instead of a step.

use swiftforge_page::{InteractivePage, Viewport};

/// Red coverage per pixel: red over white leaves `g = 255 · (1 − coverage)`.
struct Page {
    width: usize,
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
