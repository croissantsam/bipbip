//! The minimal shapes, written as display lists — the engine's own input, not a
//! parallel description of it.

use swiftforge_display::{Clip, DisplayItem, DisplayList, Paint, Rect};

/// The ink every shape is drawn in: far from white on all three channels, so a
/// coverage reads back from any of them.
pub const INK: (u8, u8, u8) = (32, 96, 160);

/// A second ink for the shapes that overlap: warm, so the mixture of the two is
/// not mistakable for either.
pub const CLAY: (u8, u8, u8) = (176, 48, 32);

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
    layers(vec![(paint, clip)])
}

/// Several ops on one canvas, blended in the order given: what the engine does,
/// one paint at a time.
pub fn stack(paints: Vec<Paint>) -> DisplayList {
    layers(paints.into_iter().map(|paint| (paint, None)).collect())
}

/// Several ops on one canvas, each with its own clip. A clip belongs to the op
/// that declared it — the painter builds one layer per op — so one op's mask must
/// never reach another's, however the two overlap.
pub fn layers(ops: Vec<(Paint, Option<Clip>)>) -> DisplayList {
    DisplayList::from_items(
        ops.into_iter()
            .map(|(paint, clip)| DisplayItem {
                node: 0,
                paint,
                clip,
            })
            .collect(),
    )
}

/// A background fill, rounded by `radius`.
pub fn fill(rect: Rect, radius: f32, color: (u8, u8, u8)) -> Paint {
    translucent(rect, radius, color, 1.0)
}

/// The same fill at `opacity`, the way a stylesheet writes `opacity: 0.5`: the ink
/// is blended over whatever is already there, its own coverage included.
pub fn translucent(rect: Rect, radius: f32, color: (u8, u8, u8), opacity: f32) -> Paint {
    Paint::FillRect {
        rect,
        color,
        corners: swiftforge_display::Corners::uniform(radius),
        blur: 0.0,
        opacity,
    }
}

/// A border ring of one `width` and one color on all four sides, drawn solid.
pub fn ring(rect: Rect, radius: f32, width: f32, color: (u8, u8, u8)) -> Paint {
    ring_with_alpha(rect, radius, width, color, 1.0, 1.0)
}

/// A ring whose four sides carry their own source alpha **and** the box its
/// opacity: two independent numbers the painter multiplies, so `0.5` and `0.5` ink
/// a quarter of the ring, not half. The engine blends `opacity × the side's own
/// alpha × the ring's coverage` once, the reference composites the even-odd path at
/// `alpha × opacity`. A shadow has no such pair — its colour alpha is folded into
/// the opacity before it reaches the display list.
pub fn ring_with_alpha(
    rect: Rect,
    radius: f32,
    width: f32,
    color: (u8, u8, u8),
    color_alpha: f32,
    opacity: f32,
) -> Paint {
    Paint::BorderRect {
        rect,
        colors: [(color.0, color.1, color.2, color_alpha); 4],
        corners: swiftforge_display::Corners::uniform(radius),
        blur: 0.0,
        top: width,
        right: width,
        bottom: width,
        left: width,
        opacity,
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
    translucent_shadow(rect, radius, dx, dy, spread, color, 1.0)
}

/// The same hard shadow at `opacity`: the silhouette is painted once, at the same
/// coverage, whatever the alpha.
pub fn translucent_shadow(
    rect: Rect,
    radius: f32,
    dx: f32,
    dy: f32,
    spread: f32,
    color: (u8, u8, u8),
    opacity: f32,
) -> Paint {
    Paint::BoxShadow {
        rect,
        corners: swiftforge_display::Corners::uniform(radius),
        dx,
        dy,
        blur: 0.0,
        spread,
        color,
        opacity,
        inset: false,
    }
}
