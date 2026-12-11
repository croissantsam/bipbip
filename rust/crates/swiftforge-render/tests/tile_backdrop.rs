//! Why: the tiled raster splits the frame into row bands, and one paint op reads
//! pixels another band owns — a backdrop filter. Its samples come from a margin
//! around the box, so a band boundary inside it would average rows no worker has
//! painted. A tiled frame must still be the serial frame, pixel for pixel.

use swiftforge_display::{Corners, DisplayItem, DisplayList, Paint, Rect};
use swiftforge_render::{render_without_text, render_without_text_parallel};

/// Horizontal black stripes on white, then a backdrop blur over the whole page:
/// every band boundary of the tiled frame falls inside the blur's reach.
fn scene() -> DisplayList {
    let mut items = Vec::new();
    for stripe in 0..10 {
        items.push(DisplayItem {
            node: 1,
            clip: None,
            paint: Paint::FillRect {
                rect: Rect {
                    x: 0.0,
                    y: (stripe * 20) as f32,
                    width: 200.0,
                    height: 10.0,
                },
                color: (0, 0, 0),
                corners: Corners::default(),
                blur: 0.0,
                opacity: 1.0,
            },
        });
    }
    items.push(DisplayItem {
        node: 2,
        clip: None,
        paint: Paint::BackdropBlur {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            corners: Corners::default(),
            blur: 6.0,
        },
    });
    DisplayList::from_items(items)
}

/// The first pixel that differs, as `(x, y, serial byte, tiled byte)`.
fn first_diff(serial: &[u8], tiled: &[u8], width: usize) -> Option<(usize, usize, u8, u8)> {
    for (i, (a, b)) in serial.iter().zip(tiled.iter()).enumerate() {
        if a != b {
            let pixel = i / 4;
            return Some((pixel % width, pixel / width, *a, *b));
        }
    }
    if serial.len() != tiled.len() {
        return Some((0, 0, 0, 0));
    }
    None
}

#[test]
fn a_backdrop_blur_frame_matches_between_serial_and_tiled() {
    let list = scene();
    let serial = render_without_text(&list, 200, 200);
    for threads in [2usize, 4, 8] {
        let tiled = render_without_text_parallel(&list, 200, 200, threads);
        assert_eq!(
            None,
            first_diff(&serial.pixels, &tiled.pixels, 200),
            "a frame with a backdrop blur differs with {threads} workers: \
             first differing pixel (x, y, serial, tiled)"
        );
    }
}

#[test]
fn the_blur_itself_is_not_a_flat_frame() {
    // Guards the fixture: if the blur painted nothing, both frames would agree
    // for the wrong reason.
    let list = scene();
    let plain: DisplayList = DisplayList::from_items(
        list.items
            .iter()
            .filter(|item| !matches!(item.paint, Paint::BackdropBlur { .. }))
            .cloned()
            .collect(),
    );
    let sharp = render_without_text(&plain, 200, 200);
    let blurred = render_without_text(&list, 200, 200);
    assert!(
        first_diff(&sharp.pixels, &blurred.pixels, 200).is_some(),
        "the backdrop blur changes no pixel, so the fixture proves nothing"
    );
}
