//! Image sampling: an image box that is being scaled is filtered, one that is
//! drawn 1:1 is copied unchanged.
//!
//! The 2x case is what a Retina frame produces: the same CSS box becomes twice
//! as wide in device pixels, and a nearest-neighbour sample would paint every
//! source pixel as a hard 2×2 block.

use swiftforge_display::{DisplayItem, DisplayList, Paint, Rect};
use swiftforge_render::render_without_text_scaled;

fn image_list(rect: Rect, pixels: Vec<u8>, width: u32, height: u32) -> DisplayList {
    DisplayList::from_items(vec![DisplayItem {
        node: 1,
        clip: None,
        paint: Paint::Image {
            rect,
            pixels,
            img_width: width,
            img_height: height,
        },
    }])
}

/// A 2×2 image: left column black, right column white.
fn black_and_white() -> Vec<u8> {
    let mut pixels = Vec::new();
    for _y in 0..2 {
        for x in 0..2 {
            if x == 0 {
                pixels.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                pixels.extend_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    pixels
}

#[test]
fn a_scaled_image_is_interpolated_not_blocky() {
    // 4 CSS px wide at 2x = 8 device px for a 2-px-wide source.
    let list = image_list(
        Rect {
            x: 0.0,
            y: 0.0,
            width: 4.0,
            height: 4.0,
        },
        black_and_white(),
        2,
        2,
    );
    let canvas = render_without_text_scaled(&list, 8, 8, 2.0);
    let row: Vec<u8> = (0..8).map(|x| canvas.pixels[(4 * 8 + x) * 4]).collect();

    // Nearest-neighbour would give exactly 0,0,0,0,255,255,255,255.
    let blended = row.iter().filter(|v| **v > 0 && **v < 255).count();
    assert!(
        blended >= 2,
        "a 2x image must be filtered between texels, got {row:?}"
    );
    assert!(
        row.windows(2).all(|w| w[0] <= w[1]),
        "the black-to-white edge stays monotonic, got {row:?}"
    );
}

#[test]
fn a_one_to_one_image_is_copied_exactly() {
    let list = image_list(
        Rect {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 2.0,
        },
        black_and_white(),
        2,
        2,
    );
    let canvas = render_without_text_scaled(&list, 4, 4, 1.0);
    let at = |x: usize, y: usize| canvas.pixels[(y * canvas.width + x) * 4];
    assert_eq!(at(0, 0), 0, "top-left texel");
    assert_eq!(at(1, 0), 255, "top-right texel");
    assert_eq!(at(0, 1), 0, "bottom-left texel");
    assert_eq!(at(1, 1), 255, "bottom-right texel");
    assert_eq!(at(0, 2), 255, "outside the image box stays background");
}

#[test]
fn a_transparent_edge_does_not_darken() {
    // Red, then fully transparent black: interpolating straight alpha would
    // pull the black into the edge and ring the image with a dark halo.
    let pixels = vec![255, 0, 0, 255, 0, 0, 0, 0];
    let list = image_list(
        Rect {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        },
        pixels,
        2,
        1,
    );
    // 2 CSS px wide at 2x: device pixel 1 is 25% of the way into the source,
    // so it is 75% red over the white canvas.
    let canvas = render_without_text_scaled(&list, 4, 2, 2.0);
    let idx = 4;
    assert_eq!(
        canvas.pixels[idx], 255,
        "premultiplied red stays full red, got {:?}",
        &canvas.pixels[idx..idx + 4]
    );
    assert!(
        (63..=65).contains(&canvas.pixels[idx + 1]),
        "the green channel is the 25% of background showing through, got {:?}",
        &canvas.pixels[idx..idx + 4]
    );
}
