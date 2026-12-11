//! The damage verifier (ADR 0055, D7).
//!
//! A wrong damage rect is a silent bug: the frame looks fine except for a stale
//! rectangle nobody notices until a scroll. This module makes that loud in debug
//! builds — the page repaints the same list whole and compares the two canvases,
//! byte for byte, and names the region that disagrees.
//!
//! Release builds never call it: the comparison walks every pixel of the frame,
//! which is exactly the cost damage tracking removes.

use swiftforge_display::Rect;

use crate::Canvas;

/// The bounding box of the device pixels where two frames differ, or `None`
/// when they are identical.
///
/// The whole frame is `None` only when the sizes, the clip and every byte agree;
/// a size mismatch is reported as the larger frame, because a host patching one
/// into the other has no correct pixels at all.
pub fn first_mismatch(damaged: &Canvas, full: &Canvas) -> Option<Rect> {
    if damaged.width != full.width || damaged.height != full.height {
        return Some(Rect {
            x: 0.0,
            y: 0.0,
            width: damaged.width.max(full.width) as f32,
            height: damaged.height.max(full.height) as f32,
        });
    }
    let width = damaged.width;
    let (mut left, mut top) = (usize::MAX, usize::MAX);
    let (mut right, mut bottom) = (0usize, 0usize);
    for y in 0..damaged.height {
        let row = y * width * 4;
        for x in 0..width {
            let at = row + x * 4;
            let a = &damaged.pixels[at..at + 4];
            let b = &full.pixels[at..at + 4];
            if a != b {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    if left == usize::MAX {
        return None;
    }
    Some(Rect {
        x: left as f32,
        y: top as f32,
        width: (right - left) as f32,
        height: (bottom - top) as f32,
    })
}

/// Whether `SF_VERIFY_DAMAGE=1` asks for the verifier.
///
/// Debug builds only, like `SF_RENDERER=in-process` (ADR 0010): a release binary
/// ignores the variable, so nobody can ship a build whose frames cost a full
/// comparison. The check reads the environment on every frame, which is a
/// syscall-free lookup of a cached block in the standard library; it only runs
/// where the verifier is compiled in.
pub fn verify_requested() -> bool {
    if !cfg!(debug_assertions) {
        return false;
    }
    std::env::var("SF_VERIFY_DAMAGE")
        .map(|flag| flag == "1" || flag.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}
