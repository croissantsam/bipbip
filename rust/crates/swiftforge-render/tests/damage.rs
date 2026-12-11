//! The damage verifier (ADR 0055, D7).
//!
//! A short damage rect paints a stale rectangle that nothing else notices: the
//! frame looks right until the stale pixels are looked at. The verifier has to
//! name the region that disagrees, or it protects nothing.

use swiftforge_render::{first_mismatch, Canvas};

#[test]
fn the_verifier_names_the_rect_that_disagrees() {
    let mut patched = Canvas::new_scaled(40, 30, 1.0);
    let full = Canvas::new_scaled(40, 30, 1.0);
    assert!(
        first_mismatch(&patched, &full).is_none(),
        "two frames of the same blank page agree"
    );

    // A patch that repainted a 3x2 block and stopped, while the frame whole
    // would have painted it larger.
    for y in 7..9 {
        for x in 10..13 {
            let at = (y * 40 + x) * 4;
            patched.pixels[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
    }
    let rect = first_mismatch(&patched, &full).expect("the stale block is named");
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (10.0, 7.0, 3.0, 2.0),
        "the rect is the pixels that disagree, not the frame"
    );

    // A frame of another size has no correct pixel at all.
    let other = Canvas::new_scaled(20, 30, 1.0);
    let whole = first_mismatch(&other, &full).expect("a size change disagrees");
    assert_eq!((whole.x, whole.y, whole.width, whole.height), (0.0, 0.0, 40.0, 30.0));
}

/// A verifier that could run in a release build would make every frame cost a
/// full comparison in production. The knob is debug-only (ADR 0055, D7).
#[test]
fn the_verifier_never_asks_for_itself_in_a_release_build() {
    if cfg!(debug_assertions) {
        return;
    }
    assert!(!swiftforge_render::verify_requested());
}
