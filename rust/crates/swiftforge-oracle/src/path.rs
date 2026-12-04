//! The paths the reference painter draws: shapes described once, the way the
//! engine describes them.
//!
//! Corners are polylines, not cubics. `tiny-skia` flattens a cubic into chords
//! with a tolerance coarse enough to cut *inside* a small arc: measured on its own
//! `push_circle`, an r=20 disc comes out 7.4 px² short of πr² and an r=10 one 6.3
//! px² short, non-monotonically — the flattening splits differently per curve. The
//! same circle as a 128-segment polyline lands within 0.3 px², its own
//! antialiasing's noise. Charging that 7.4 px² to the engine would make the oracle
//! measure the reference's shortcut.

use std::f32::consts::PI;

use swiftforge_display::Rect;
use tiny_skia::{Path, PathBuilder};

/// How far a chord may sit inside the circle: 0.005 px, which leaves a quarter arc
/// under a square pixel short — inside the reference's own antialiasing noise, and
/// far below the engine's 1/16 px coverage step. It fixes the segment count, so a
/// bigger corner gets proportionally more chords rather than a coarser one.
const SAGITTA: f32 = 0.005;

/// The radius the engine actually draws with: at most half a side, which is also
/// what keeps every straight stretch non-negative.
pub fn clamp_radius(rect: &Rect, radius: f32) -> f32 {
    radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0)
}

/// The number of chords a quarter arc of radius `r` is cut into.
///
/// A chord subtending `θ` misses the circle by `r·(1 − cos(θ/2))`, so
/// `θ ≤ 2·√(2·SAGITTA / r)` and a quarter arc needs `(π/4)·√(r / (2·SAGITTA))`
/// chords: 35.1 at r=20 and 78.5 at r=100, rounded up to 36 and 79.
pub fn chords_per_quarter(r: f32) -> usize {
    if r <= 0.0 {
        return 0;
    }
    let count = (PI / 4.0) * (r / (2.0 * SAGITTA)).sqrt();
    (count.ceil() as usize).clamp(2, 512)
}

/// A rect with radius-`radius` corners.
pub(crate) fn rounded_rect(rect: &Rect, radius: f32) -> Path {
    let mut builder = PathBuilder::new();
    add_rounded_rect(&mut builder, rect, radius);
    builder
        .finish()
        .expect("a rounded rect is a well-formed path")
}

/// The ring of a border of one `width`, as two subpaths: the outer rounded rect
/// and the rect inset by the width. Filled even-odd, that is exactly the area the
/// engine's `draw_border` keeps — outer coverage minus inner coverage — with the
/// inner radius it derives, `radius - width`.
pub(crate) fn rounded_ring(rect: &Rect, radius: f32, width: f32) -> Path {
    let r = clamp_radius(rect, radius);
    let inner = Rect {
        x: rect.x + width,
        y: rect.y + width,
        width: (rect.width - 2.0 * width).max(0.0),
        height: (rect.height - 2.0 * width).max(0.0),
    };
    let inner_radius = (r - width).max(0.0);
    let mut builder = PathBuilder::new();
    add_rounded_rect(&mut builder, rect, r);
    // A band wider than half the box has no inside left: the ring is the box.
    if inner.width > 0.0 && inner.height > 0.0 {
        add_rounded_rect(&mut builder, &inner, inner_radius);
    }
    builder
        .finish()
        .expect("a rounded ring is a well-formed path")
}

/// Add one rounded rect as a closed subpath: four straights and, when the radius
/// is non-zero, four quarter arcs walked clockwise from the top.
fn add_rounded_rect(builder: &mut PathBuilder, rect: &Rect, radius: f32) {
    let r = clamp_radius(rect, radius);
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.width, rect.y + rect.height);
    builder.move_to(x0 + r, y0);
    builder.line_to(x1 - r, y0);
    if r > 0.0 {
        // Top-right, from the top of its circle to its right.
        add_arc(builder, x1 - r, y0 + r, r, -PI / 2.0, 0.0);
    }
    builder.line_to(x1, y1 - r);
    if r > 0.0 {
        add_arc(builder, x1 - r, y1 - r, r, 0.0, PI / 2.0);
    }
    builder.line_to(x0 + r, y1);
    if r > 0.0 {
        add_arc(builder, x0 + r, y1 - r, r, PI / 2.0, PI);
    }
    builder.line_to(x0, y0 + r);
    if r > 0.0 {
        add_arc(builder, x0 + r, y0 + r, r, PI, 3.0 * PI / 2.0);
    }
    builder.close();
}

/// Add an arc from angle `from` to `to` as chords. The first point is the current
/// position, so it is not repeated.
fn add_arc(builder: &mut PathBuilder, cx: f32, cy: f32, r: f32, from: f32, to: f32) {
    let chords = chords_per_quarter(r);
    for step in 1..=chords {
        let angle = from + (to - from) * step as f32 / chords as f32;
        builder.line_to(cx + r * angle.cos(), cy + r * angle.sin());
    }
}
