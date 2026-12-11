//! Does the Metal backend paint what the software rasterizer paints?
//!
//! The comparison is byte for byte on a scene this backend claims to cover: one
//! opaque, square solid rectangle on a white canvas. A machine with no Metal
//! device prints `SKIP` and passes — there is nothing to compare, and pretending
//! otherwise would be a result nobody measured. A device that exists but fails
//! to build the pipeline **fails**, because that is a real defect.
//!
//! Run it with the backend on:
//!
//! ```sh
//! cargo test -p swiftforge-gpu --features metal -- --nocapture
//! ```

#![cfg(feature = "metal")]

use swiftforge_display::{DisplayItem, DisplayList, Paint, Rect};
use swiftforge_gpu::{metal_available, Backend, MetalBackend};
use swiftforge_render::render_without_text;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

fn scene() -> DisplayList {
    DisplayList::from_items(vec![DisplayItem {
        node: 1,
        paint: Paint::FillRect {
            rect: Rect {
                x: 8.0,
                y: 6.0,
                width: 20.0,
                height: 12.0,
            },
            color: (28, 96, 200),
            corners: Default::default(),
            blur: 0.0,
            opacity: 1.0,
        },
        clip: None,
    }])
}

#[test]
fn metal_and_software_paint_the_same_solid_rect() {
    if !metal_available() {
        println!("SKIP: no Metal device on this machine");
        return;
    }
    let list = scene();
    let reference = render_without_text(&list, WIDTH as usize, HEIGHT as usize);
    let mut backend = match MetalBackend::new() {
        Ok(backend) => backend,
        Err(swiftforge_gpu::Error::Unavailable) => {
            println!("SKIP: the device disappeared between the probe and the build");
            return;
        }
        Err(error) => panic!("the Metal pipeline did not build: {error}"),
    };
    let pixels = backend
        .render(&list, WIDTH, HEIGHT)
        .expect("a solid rect is inside the covered subset");

    assert_eq!(pixels.len(), reference.pixels.len(), "buffer size");
    let differing: Vec<usize> = pixels
        .iter()
        .zip(reference.pixels.iter())
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| i)
        .collect();
    assert!(
        differing.is_empty(),
        "{} of {} bytes differ; first at {} (metal {:?}, software {:?})",
        differing.len(),
        pixels.len(),
        differing[0],
        &pixels[differing[0] - differing[0] % 4..][..4],
        &reference.pixels[differing[0] - differing[0] % 4..][..4],
    );
}

#[test]
fn an_op_outside_the_subset_is_refused_not_dropped() {
    let mut backend = match MetalBackend::new() {
        Ok(backend) => backend,
        Err(swiftforge_gpu::Error::Unavailable) => {
            println!("SKIP: no Metal device on this machine");
            return;
        }
        Err(error) => panic!("the Metal pipeline did not build: {error}"),
    };
    let list = DisplayList::from_items(vec![DisplayItem {
        node: 1,
        paint: Paint::BoxShadow {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            corners: Default::default(),
            dx: 1.0,
            dy: 1.0,
            blur: 2.0,
            spread: 0.0,
            color: (0, 0, 0),
            opacity: 1.0,
            inset: false,
        },
        clip: None,
    }]);
    match backend.render(&list, WIDTH, HEIGHT) {
        Err(swiftforge_gpu::Error::Unsupported(op)) => {
            assert!(op.contains("BoxShadow"), "named the wrong op: {op}");
        }
        other => panic!("a box shadow must be refused, got {other:?}"),
    }
}
