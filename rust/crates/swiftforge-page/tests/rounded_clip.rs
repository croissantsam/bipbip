#![cfg(target_os = "macos")]
//! `overflow: hidden` with a `border-radius`: the content is cropped to a rounded
//! shape, not just to a rectangle.

use swiftforge_page::{InteractivePage, Viewport};

struct Shot {
    width: usize,
    pixels: Vec<u8>,
    /// Bounding box of the red pixels and how many there are.
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    red: usize,
}

impl Shot {
    fn of(html: &str) -> Shot {
        let mut page = InteractivePage::new(
            html,
            Viewport {
                width: 300.0,
                height: 300.0,
            },
        );
        page.render();
        let canvas = page.canvas().expect("canvas");
        let width = canvas.width as usize;
        let (mut x0, mut y0, mut x1, mut y1, mut red) = (usize::MAX, usize::MAX, 0, 0, 0);
        for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
            if px[0] == 255 && px[1] == 0 && px[2] == 0 {
                let (x, y) = (i % width, i / width);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                red += 1;
            }
        }
        assert!(red > 0, "no red pixels");
        Shot {
            width,
            pixels: canvas.pixels.clone(),
            x0,
            y0,
            x1,
            y1,
            red,
        }
    }

    fn is_red(&self, x: usize, y: usize) -> bool {
        let i = (y * self.width + x) * 4;
        self.pixels[i] == 255 && self.pixels[i + 1] == 0 && self.pixels[i + 2] == 0
    }
}

const CHILD: &str =
    "<div style='width: 200px; height: 200px; background: #ff0000'></div>";

#[test]
fn a_rounded_hidden_box_crops_the_corners() {
    let shot = Shot::of(&format!(
        "<div style='overflow: hidden; border-radius: 50px; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    assert_eq!(shot.x1 + 1 - shot.x0, 100, "still 100 columns wide");
    assert_eq!(shot.y1 + 1 - shot.y0, 100, "and 100 rows tall");
    assert!(
        !shot.is_red(shot.x0, shot.y0),
        "the top-left corner is cropped away"
    );
    assert!(
        !shot.is_red(shot.x1, shot.y1),
        "so is the bottom-right one"
    );
    assert!(
        shot.is_red((shot.x0 + shot.x1) / 2, (shot.y0 + shot.y1) / 2),
        "the middle is painted"
    );
    // A 50px radius on a 100px box is a circle: π · 50² ≈ 7854 of 10000 pixels.
    assert!(
        (6000..9200).contains(&shot.red),
        "a circle, not a square: {} red pixels",
        shot.red
    );
}

#[test]
fn without_a_radius_the_same_box_paints_a_square() {
    let shot = Shot::of(&format!(
        "<div style='overflow: hidden; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    assert_eq!(shot.red, 100 * 100, "every pixel of the box is red");
    assert!(shot.is_red(shot.x0, shot.y0), "the corner is painted");
}

#[test]
fn a_small_radius_only_rounds_the_corners() {
    let shot = Shot::of(&format!(
        "<div style='overflow: hidden; border-radius: 10px; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    assert!(
        !shot.is_red(shot.x0, shot.y0),
        "the very corner pixel is cropped"
    );
    assert!(
        shot.is_red(shot.x0 + 12, shot.y0 + 12),
        "but the box is filled well before the middle"
    );
    // Each corner loses a 10x10 square minus a quarter of a 78.5px circle, ~21.5
    // pixels, so all four are ~86 of 10000 — corners, not a circle.
    let cropped = 100 * 100 - shot.red;
    assert!(
        (60..120).contains(&cropped),
        "four 10px corners, not a circle: {cropped} pixels cropped"
    );
}

#[test]
fn a_rounded_clip_does_not_leak_into_a_square_ancestor() {
    // The rounded box sits inside a bigger square hidden box: the corners of the
    // rounded box stay cropped, and the ancestor's extra area stays unpainted.
    let shot = Shot::of(&format!(
        "<div style='overflow: hidden; width: 200px; height: 200px'>\
         <div style='overflow: hidden; border-radius: 50px; width: 100px; height: 100px'>{CHILD}</div>\
         </div>"
    ));
    assert_eq!(shot.x1 + 1 - shot.x0, 100, "no paint outside the rounded box");
    assert!(!shot.is_red(shot.x0, shot.y0), "its corner stays cropped");
}
