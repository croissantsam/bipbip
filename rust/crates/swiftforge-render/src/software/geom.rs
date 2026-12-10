//! Shape geometry shared by fills and borders: rounded coverage, the signed
//! distance a shadow's edge falls off with, and the point-in-rounded-rect test.

use swiftforge_display::Rect;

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
