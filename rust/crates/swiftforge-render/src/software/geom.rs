//! Shape geometry shared by fills and borders: rounded coverage, the signed
//! distance a shadow's edge falls off with, and the point-in-rounded-rect test.

use swiftforge_display::{Corner, Corners, Rect};

/// The signed distance from a pixel centre to a rounded rect's edge, negative
/// inside it. Chosen over a coverage so a shadow's edge can fall off smoothly.
pub(super) fn rounded_distance(rect: &Rect, radius: f32, x: usize, y: usize) -> f32 {
    let r = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let hx = rect.width / 2.0 - r;
    let hy = rect.height / 2.0 - r;
    let qx = (px - (rect.x + rect.width / 2.0)).abs() - hx;
    let qy = (py - (rect.y + rect.height / 2.0)).abs() - hy;
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

pub(super) fn rounded_coverage(rect: &Rect, radius: f32, x: usize, y: usize) -> f32 {
    let r = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let inside = px >= rect.x && px <= rect.x + rect.width
        && py >= rect.y && py <= rect.y + rect.height;
    let in_x_band = px < rect.x + r || px > rect.x + rect.width - r;
    let in_y_band = py < rect.y + r || py > rect.y + rect.height - r;
    if r <= 0.0 || !(in_x_band && in_y_band) {
        return if inside { 1.0 } else { 0.0 };
    }
    let mut hits = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let qx = x as f32 + (sx as f32 + 0.5) / 4.0;
            let qy = y as f32 + (sy as f32 + 0.5) / 4.0;
            if inside_rounded(qx, qy, rect, r) {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.0
}

/// Is a point inside an axis-aligned rect whose four corners are ellipses?
///
/// A point is in a corner's ellipse only when it lies in that corner's own
/// quadrant box, so a corner with a small vertical radius leaves a straight
/// stretch below its arc, as CSS paints it.
pub(super) fn inside_corners(px: f32, py: f32, rect: &Rect, corners: &Corners) -> bool {
    if px < rect.x || py < rect.y || px > rect.x + rect.width || py > rect.y + rect.height {
        return false;
    }
    let left = px < rect.x + corners.tl.x;
    let right = px > rect.x + rect.width - corners.tr.x;
    let top = py < rect.y + corners.tl.y;
    let bottom = py > rect.y + rect.height - corners.br.y;
    let corner = if left && top {
        Some((corners.tl, rect.x + corners.tl.x, rect.y + corners.tl.y))
    } else if right && top {
        Some((
            corners.tr,
            rect.x + rect.width - corners.tr.x,
            rect.y + corners.tr.y,
        ))
    } else if right && bottom {
        Some((
            corners.br,
            rect.x + rect.width - corners.br.x,
            rect.y + rect.height - corners.br.y,
        ))
    } else if left && bottom {
        Some((
            corners.bl,
            rect.x + corners.bl.x,
            rect.y + rect.height - corners.bl.y,
        ))
    } else {
        None
    };
    match corner {
        Some((c, cx, cy)) => inside_ellipse(px, py, c, cx, cy),
        None => true,
    }
}

fn inside_ellipse(px: f32, py: f32, corner: Corner, cx: f32, cy: f32) -> bool {
    if corner.x <= 0.0 || corner.y <= 0.0 {
        return true;
    }
    let dx = (px - cx) / corner.x;
    let dy = (py - cy) / corner.y;
    dx * dx + dy * dy <= 1.0
}

/// How much of pixel `(x, y)` a rect with four elliptical corners covers, 0..1.
/// Pixels near a corner are supersampled 4x4 so the arcs are antialiased; every
/// other pixel is wholly in or out.
pub(super) fn corners_coverage(rect: &Rect, corners: &Corners, x: usize, y: usize) -> f32 {
    // A radius the box cannot hold is scaled down, as CSS does; a clip built by
    // hand (a test, a host) may never have been through the layout's own fit.
    let fitted;
    let corners = if corners.tl.x + corners.tr.x > rect.width
        || corners.bl.x + corners.br.x > rect.width
        || corners.tl.y + corners.bl.y > rect.height
        || corners.tr.y + corners.br.y > rect.height
    {
        fitted = corners.fit(rect.width, rect.height);
        &fitted
    } else {
        corners
    };
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let inside_rect = px >= rect.x
        && px <= rect.x + rect.width
        && py >= rect.y
        && py <= rect.y + rect.height;
    if corners.is_zero() {
        return if inside_rect { 1.0 } else { 0.0 };
    }
    let near = (px < rect.x + corners.tl.x + 1.0 && py < rect.y + corners.tl.y + 1.0)
        || (px > rect.x + rect.width - corners.tr.x - 1.0
            && py < rect.y + corners.tr.y + 1.0)
        || (px > rect.x + rect.width - corners.br.x - 1.0
            && py > rect.y + rect.height - corners.br.y - 1.0)
        || (px < rect.x + corners.bl.x + 1.0
            && py > rect.y + rect.height - corners.bl.y - 1.0);
    if !near {
        return if inside_rect { 1.0 } else { 0.0 };
    }
    let mut hits = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let qx = x as f32 + (sx as f32 + 0.5) / 4.0;
            let qy = y as f32 + (sy as f32 + 0.5) / 4.0;
            if inside_corners(qx, qy, rect, corners) {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.0
}

/// Is a point inside an axis-aligned rect with rounded corners?
pub(super) fn inside_rounded(px: f32, py: f32, rect: &Rect, radius: f32) -> bool {
    if px < rect.x || py < rect.y || px > rect.x + rect.width || py > rect.y + rect.height {
        return false;
    }
    if radius <= 0.0 {
        return true;
    }
    let cx = if px < rect.x + radius {
        rect.x + radius
    } else if px > rect.x + rect.width - radius {
        rect.x + rect.width - radius
    } else {
        px
    };
    let cy = if py < rect.y + radius {
        rect.y + radius
    } else if py > rect.y + rect.height - radius {
        rect.y + rect.height - radius
    } else {
        py
    };
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= radius * radius
}
