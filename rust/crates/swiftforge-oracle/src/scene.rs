//! The minimal shapes, written as display lists — the engine's own input, not a
//! parallel description of it.

use swiftforge_display::{Clip, DisplayItem, DisplayList, Paint, Rect};

/// The ink every shape is drawn in: far from white on all three channels, so a
/// coverage reads back from any of them.
pub const INK: (u8, u8, u8) = (32, 96, 160);

pub fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// A list of one op, optionally clipped.
pub fn one(paint: Paint, clip: Option<Clip>) -> DisplayList {
    DisplayList::from_items(vec![DisplayItem {
        node: 0,
        paint,
        clip,
    }])
}

/// A background fill, rounded by `radius`.
pub fn fill(rect: Rect, radius: f32, color: (u8, u8, u8)) -> Paint {
    Paint::FillRect {
        rect,
        color,
        border_radius: radius,
        opacity: 1.0,
    }
}

/// A border ring of one `width` and one color on all four sides, drawn solid.
pub fn ring(rect: Rect, radius: f32, width: f32, color: (u8, u8, u8)) -> Paint {
    Paint::BorderRect {
        rect,
        colors: [(color.0, color.1, color.2, 1.0); 4],
        border_radius: radius,
        top: width,
        right: width,
        bottom: width,
        left: width,
        opacity: 1.0,
        styles: [0; 4],
    }
}

/// A hard `box-shadow`: the silhouette grown by `spread` and moved by `(dx, dy)`,
/// with no blur.
pub fn shadow(
    rect: Rect,
    radius: f32,
    dx: f32,
    dy: f32,
    spread: f32,
    color: (u8, u8, u8),
) -> Paint {
    Paint::BoxShadow {
        rect,
        border_radius: radius,
        dx,
        dy,
        blur: 0.0,
        spread,
        color,
        opacity: 1.0,
        inset: false,
    }
}
