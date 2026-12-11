//! Borders: the ring, the antialiased arcs, and the dash pattern that follows
//! the ring's own path.

use swiftforge_display::{Corners, Rect};

use super::geom::{corners_coverage, corners_distance, reach, soft_coverage};
use super::{Canvas, Color};

/// How much of pixel `(x, y)` is inside `rect` with radius-`radius` corners, 0..1.
/// Pixels away from the corners are wholly in or out; corner pixels are supersampled
/// 4x4 so the arc is antialiased instead of stepped.
/// The width of side `side` (0 = top, 1 = right, 2 = bottom, 3 = left).
fn side_width(widths: (f32, f32, f32, f32), side: usize) -> f32 {
    let (top, right, bottom, left) = widths;
    [top, right, bottom, left][side]
}

/// Which side of a border ring a point belongs to: the one whose outer edge it is
/// nearest, among the sides that actually paint. A zero-width side is not part of
/// the ring, and letting it win the nearest-edge test would leave the rows it
/// happens to be closest to unpainted — `border-left: 2px dashed` lost the top of
/// its strip that way. `None` when no side has a width.
///
/// The same answer picks a pixel's color and its dash phase, so the two can never
/// disagree: 0 = top, 1 = right, 2 = bottom, 3 = left.
pub fn border_side_at(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    px: f32,
    py: f32,
) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for (distance, side) in [
        (py - rect.y, 0usize),
        (rect.y + rect.height - py, 2),
        (px - rect.x, 3),
        (rect.x + rect.width - px, 1),
    ] {
        if side_width(widths, side) <= 0.0 {
            continue;
        }
        if best.map_or(true, |chosen| distance < chosen.0) {
            best = Some((distance, side));
        }
    }
    best.map(|(_, side)| side)
}

/// The radius the ring is drawn with: at most half a side, which is also what
/// keeps every straight stretch non-negative.
fn ring_radius(rect: &Rect, radius: f32) -> f32 {
    radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0)
}

/// The length of one dash: three border widths, or one for a dot.
fn dash_length(style: u8, width: f32) -> f32 {
    if style == 2 {
        width
    } else {
        width * 3.0
    }
}

/// Whether `offset` along a path `length` long falls in a dash. The gaps are
/// fitted so that a whole number of dashes fits the path: the first opens at 0
/// and the last ends where the path does, so the path does not end in a gap.
fn dash_covers(offset: f32, length: f32, dash: f32) -> bool {
    let count = ((length + dash) / (dash * 2.0)).floor().max(1.0);
    let (dash, gap) = if count > 1.0 {
        (dash, (length - count * dash) / (count - 1.0))
    } else {
        (length, 0.0)
    };
    offset.rem_euclid(dash + gap) < dash
}

/// Whether a `dashed`/`dotted` border paints at `(px, py)`.
///
/// The pattern is a length along the ring's path, measured from the point where
/// it opens: arc length around the rounded corners, not x or y across them, so a
/// dash wraps around a corner instead of being cut by it. A dash is three border
/// widths long and a dot one width, and the gaps are stretched so that a whole
/// number of dashes fits the path. When the four sides agree on width and style
/// that path is the whole perimeter, so one motif runs round the ring; otherwise
/// each side keeps its own share of it, cut from its own corner. `radius` is the
/// ring's outer radius (0 for a square ring). `style` 0 paints the whole ring.
pub fn border_stroke_on(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    radius: f32,
    style: u8,
    px: f32,
    py: f32,
) -> bool {
    match border_side_at(rect, widths, px, py) {
        Some(side) => ring_stroke_on(rect, widths, radius, side, &[style; 4], px, py),
        None => false,
    }
}

/// Whether the ring paints at `(px, py)`, which belongs to `side`.
///
/// Only `dashed` and `dotted` cut the ring, and `styles[side]` is the side's own
/// style, so one guard serves both branches. A ring whose four sides agree on
/// width and style is one closed path, so its pattern runs round the whole
/// perimeter ([`perimeter_stroke_on`]); a ring whose sides disagree keeps a
/// pattern per side, each cut from its own corner: four patterns cannot be one
/// motif.
fn ring_stroke_on(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    radius: f32,
    side: usize,
    styles: &[u8; 4],
    px: f32,
    py: f32,
) -> bool {
    let style = styles[side];
    if style != 1 && style != 2 {
        return true;
    }
    let width = side_width(widths, side);
    let uniform = [widths.0, widths.1, widths.2, widths.3]
        .iter()
        .all(|w| *w == width)
        && styles.iter().all(|s| *s == style);
    if uniform {
        perimeter_stroke_on(rect, radius, side, style, width, px, py)
    } else {
        side_stroke_on(rect, radius, side, style, width, px, py)
    }
}

/// Whether a uniform ring of `width`, drawn with `style`, paints at `(px, py)`.
///
/// The four sides are shares of one closed path, taken in path order: the top,
/// then the right downwards, then the bottom leftwards, then the left upwards.
/// The dash count and the gaps are fitted to the whole perimeter instead of to
/// each side, so the motif runs through the corners: a dash straddles a corner
/// instead of meeting a fresh pattern at it.
fn perimeter_stroke_on(
    rect: &Rect,
    radius: f32,
    side: usize,
    style: u8,
    width: f32,
    px: f32,
    py: f32,
) -> bool {
    let r = ring_radius(rect, radius);
    let quarter_arc = std::f32::consts::FRAC_PI_2 * r;
    // The share of each side: its straight stretch plus half of each corner arc.
    let horizontal = (rect.width - 2.0 * r) + quarter_arc;
    let vertical = (rect.height - 2.0 * r) + quarter_arc;
    let perimeter = 2.0 * (horizontal + vertical);
    // Where the side opens on the path (the top, then the right downwards, the
    // bottom leftwards and the left upwards) and how long its share is.
    let (start, share) = match side {
        0 => (0.0, horizontal),
        1 => (horizontal, vertical),
        2 => (horizontal + vertical, horizontal),
        _ => (2.0 * horizontal + vertical, vertical),
    };
    // The top and the right are walked the way their own offset runs; the bottom
    // and the left are their share read backwards.
    let along = side_path_offset(rect, r, side, px, py);
    let walked = if side == 2 || side == 3 {
        share - along
    } else {
        along
    };
    let path = (start + walked).rem_euclid(perimeter);
    dash_covers(path, perimeter, dash_length(style, width))
}

/// Whether side `side`, drawn with `style`, paints at `(px, py)`. The caller
/// already knows the side, so a pixel's color and its dash phase cost one
/// lookup between them.
fn side_stroke_on(
    rect: &Rect,
    radius: f32,
    side: usize,
    style: u8,
    width: f32,
    px: f32,
    py: f32,
) -> bool {
    let r = ring_radius(rect, radius);
    let span = if side == 0 || side == 2 {
        rect.width
    } else {
        rect.height
    };
    // A side owns its straight stretch plus half of each corner arc that ends it.
    let length = (span - 2.0 * r) + std::f32::consts::PI * r / 2.0;
    let along = side_path_offset(rect, r, side, px, py);
    if !(0.0..length).contains(&along) {
        return false;
    }
    dash_covers(along, length, dash_length(style, width))
}

/// Arc length along `side`'s share of the ring's path, from the middle of the
/// corner that opens it to the path point nearest the pixel.
///
/// Seen in its own frame, every side is the top of a rect: `u` runs along the side
/// and `v` into the band, and the share opens through a corner arc at `u < r` and
/// closes through one at `u > span - r`. One frame serves all four sides.
///
/// `u` is the side's distance from its low-coordinate corner, which is what the
/// pattern was measured by before it followed the path: at `r` 0 the corners vanish
/// and this returns exactly the old axis phase, which the equivalence test pins.
///
/// The corner terms are what make a dash bend: a pixel there is placed by its angle
/// round the corner's centre, so the pattern keeps its rate through the arc.
fn side_path_offset(rect: &Rect, r: f32, side: usize, px: f32, py: f32) -> f32 {
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.width, rect.y + rect.height);
    let (u, v, span) = match side {
        0 => (px - x0, py - y0, rect.width),
        1 => (py - y0, x1 - px, rect.height),
        2 => (px - x0, y1 - py, rect.width),
        _ => (py - y0, px - x0, rect.height),
    };
    let eighth = std::f32::consts::FRAC_PI_4 * r;
    if u < r && v < r {
        // Opening corner: the share starts at its middle, 45° round.
        r * ((r - v).atan2(r - u) - std::f32::consts::FRAC_PI_4)
    } else if u > span - r && v < r {
        // Closing corner: the share ends at its middle, 45° round.
        eighth + (span - 2.0 * r) + r * (u - (span - r)).atan2(r - v)
    } else {
        eighth + (u - r)
    }
}

impl Canvas {
    /// Paint a border ring: inside the (rounded) border rect but outside the
    /// rect inset by the per-side border widths.
    pub(super) fn draw_border(
        &mut self,
        rect: &Rect,
        colors: &[(u8, u8, u8, f32); 4],
        corners: &Corners,
        blur: f32,
        widths: (f32, f32, f32, f32),
        alpha: f32,
        styles: &[u8; 4],
    ) {
        let (top, right, bottom, left) = widths;
        if top <= 0.0 && right <= 0.0 && bottom <= 0.0 && left <= 0.0 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let inner = Rect {
            x: rect.x + left,
            y: rect.y + top,
            width: (rect.width - left - right).max(0.0),
            height: (rect.height - top - bottom).max(0.0),
        };
        // Each inner corner loses the borders that meet it on its own axes, so
        // the ring keeps its band width round a mixed or elliptical corner.
        let inner_corners = corners.inset(top, right, bottom, left);
        // The dash pattern still keeps one number: the largest radius, which is
        // what the old single-radius ring measured its arcs with.
        let rad = corners.max();
        // A blurred ring fades at both of its edges, so the box has no sharp
        // line left: the band is the soft outer shape minus the soft inner one.
        let edge = |shape: &Rect, radii: &Corners, x: usize, y: usize| {
            if blur > 0.0 {
                soft_coverage(corners_distance(shape, radii, x, y), blur)
            } else {
                corners_coverage(shape, radii, x, y)
            }
        };
        let area = reach(rect, blur);
        let (x0, y0, x1, y1) = self.bounds(&area);
        for y in y0..y1 {
            for x in x0..x1 {
                // The ring is what the outer shape covers and the inner one does
                // not, so both arcs are antialiased by the same measure.
                let ring = (edge(rect, corners, x, y) - edge(&inner, &inner_corners, x, y))
                    .clamp(0.0, 1.0);
                if ring <= 0.0 {
                    continue;
                }
                // The side owns both this pixel's color and its dash phase, so it is
                // resolved once: a color can never land on a dash that side would not
                // have painted.
                let Some(side) = border_side_at(rect, widths, x as f32 + 0.5, y as f32 + 0.5)
                else {
                    continue;
                };
                // A dashed or dotted border is the same ring, cut into lengths — with
                // the side's own style and its own dash length.
                if !ring_stroke_on(
                    rect,
                    widths,
                    rad,
                    side,
                    styles,
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                ) {
                    continue;
                }
                let (r, g, b, side_alpha) = colors[side];
                if side_alpha <= 0.0 {
                    continue;
                }
                let cov = ring * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(x, y);
                self.blend(idx, Color { r, g, b }, a * side_alpha * cov);
            }
        }
    }
}
