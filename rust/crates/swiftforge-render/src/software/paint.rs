//! The paint loop: walk a display list, map each op through the device scale,
//! and draw it upright or through its turn.

use swiftforge_display::{DisplayList, Paint, Rect};

use super::fill::sample_bilinear;
use super::text::draw_text;
use super::{Canvas, Color};

/// Render a display list onto a fresh canvas of the given size.
pub fn render(list: &DisplayList, width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    paint_list(&mut canvas, list, true);
    canvas
}

/// Render only non-text paint ops (fills). Used when the host (CoreText)
/// rasterizes text itself from the display list's text runs.
pub fn render_without_text(list: &DisplayList, width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    paint_list(&mut canvas, list, false);
    canvas
}

/// Paint the non-text ops of `list` onto an existing canvas.
///
/// Everything on the canvas that is not painted — a shifted previous frame,
/// for instance — survives, and [`Canvas::damage`] confines the work to the
/// region that actually changed.
pub fn paint_without_text(canvas: &mut Canvas, list: &DisplayList) {
    paint_list(canvas, list, false);
}

/// Render the non-text paint at `scale` device pixels per CSS pixel.
///
/// The display list stays in CSS pixels — layout, hit testing and the text runs
/// the host shapes all keep working in them — and each primitive is mapped
/// through the scale here, so a Retina frame is rasterized at the backing
/// resolution instead of being upscaled by the host afterwards.
pub fn render_without_text_scaled(
    list: &DisplayList,
    width: usize,
    height: usize,
    scale: f32,
) -> Canvas {
    let mut canvas = Canvas::new_scaled(width, height, scale);
    paint_list(&mut canvas, list, false);
    canvas
}

/// Paint every item of `list`, text runs included only when `text` is set.
pub(super) fn paint_list(canvas: &mut Canvas, list: &DisplayList, text: bool) {
    for (index, item) in list.items.iter().enumerate() {
        let clip = item.clip.map(|c| canvas.scale_clip(c));
        canvas.clip = clip;
        match list.rotation_at(index) {
            Some(rot) if rot.angle != 0.0 => paint_turned(canvas, item, rot, text),
            _ => paint_item(canvas, item, text),
        }
    }
}

/// Paint one item upright, with the clip and scale the canvas already carries.
pub(super) fn paint_item(canvas: &mut Canvas, item: &swiftforge_display::DisplayItem, text: bool) {
    match &item.paint {
            // The rounded form, not the square one: `border-radius` backgrounds are
            // what the shell's page image is made of.
            Paint::FillRect { rect, color, corners, blur, opacity } => {
                let rect = canvas.scale_rect(rect);
                let corners = canvas.scale_corners(corners);
                canvas.fill_rect_rounded(
                    &rect,
                    Color { r: color.0, g: color.1, b: color.2 },
                    &corners,
                    canvas.scale_px(*blur),
                    *opacity,
                );
            }
            Paint::Gradient { rect, gradient, corners, blur, opacity } => {
                let rect = canvas.scale_rect(rect);
                let corners = canvas.scale_corners(corners);
                canvas.fill_gradient(
                    &rect,
                    gradient,
                    &corners,
                    canvas.scale_px(*blur),
                    *opacity,
                );
            }
            Paint::BorderRect { rect, colors, corners, blur, top, right, bottom, left, opacity, styles } => {
                let rect = canvas.scale_rect(rect);
                let corners = canvas.scale_corners(corners);
                canvas.draw_border(
                    &rect,
                    colors,
                    &corners,
                    canvas.scale_px(*blur),
                    (
                        canvas.scale_px(*top),
                        canvas.scale_px(*right),
                        canvas.scale_px(*bottom),
                        canvas.scale_px(*left),
                    ),
                    *opacity,
                    styles,
                );
            }
            Paint::BoxShadow { rect, corners, dx, dy, blur, spread, color, opacity, inset } => {
                let rect = canvas.scale_rect(rect);
                let radius = canvas.scale_px(corners.max());
                let offset = (canvas.scale_px(*dx), canvas.scale_px(*dy));
                let blur = canvas.scale_px(*blur);
                let spread = canvas.scale_px(*spread);
                let color = Color { r: color.0, g: color.1, b: color.2 };
                if *inset {
                    canvas.fill_inset_shadow(&rect, radius, offset, blur, spread, color, *opacity);
                } else {
                    canvas.fill_shadow(&rect, radius, offset, blur, spread, color, *opacity);
                }
            }
            Paint::BackdropBlur { rect, corners, blur } => {
                let rect = canvas.scale_rect(rect);
                let corners = canvas.scale_corners(corners);
                canvas.backdrop_blur(&rect, &corners, *blur);
            }
            Paint::Image { rect, pixels, img_width, img_height } => {
                let rect = canvas.scale_rect(rect);
                canvas.draw_image(&rect, pixels, *img_width, *img_height);
            }
            Paint::TextRun { x, baseline_y, font_size, color, text: run, .. } => {
                if text {
                    draw_text(
                        canvas,
                        canvas.scale_px(*x),
                        canvas.scale_px(*baseline_y),
                        canvas.scale_px(*font_size),
                        *color,
                        run,
                    );
                }
            }
    }
}

/// The area an op covers, before any turn: used to size the tile a turned op
/// is rasterized into.
pub(super) fn paint_bounds(paint: &Paint) -> Option<Rect> {
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::BoxShadow { rect, .. }
        | Paint::BackdropBlur { rect, .. }
        | Paint::Image { rect, .. } => Some(*rect),
        // The display list carries a run's start and its face, not its width;
        // a character is a little narrower than its font size on average.
        Paint::TextRun { x, baseline_y, font_size, text, .. } => Some(Rect {
            x: *x,
            y: *baseline_y - *font_size,
            width: (text.chars().count() as f32 * *font_size * 0.6).max(1.0),
            height: *font_size * 1.4,
        }),
    }
}

/// Move a paint op by `(dx, dy)` in CSS pixels.
pub(super) fn shift_paint_xy(paint: &mut Paint, dx: f32, dy: f32) {
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::BoxShadow { rect, .. }
        | Paint::BackdropBlur { rect, .. }
        | Paint::Image { rect, .. } => {
            rect.x += dx;
            rect.y += dy;
        }
        Paint::TextRun { x, baseline_y, .. } => {
            *x += dx;
            *baseline_y += dy;
        }
    }
}

/// Paint one item turned by `rot` about its `transform-origin`.
///
/// The op is rasterized into a tile of its own turned bounding box and copied
/// back through the inverse turn, so every primitive — fill, gradient, border,
/// shadow, image, text — turns without each one learning to draw a rotated
/// shape. The tile is as large as the op reaches, not as large as the viewport.
pub(super) fn paint_turned(
    canvas: &mut Canvas,
    item: &swiftforge_display::DisplayItem,
    rot: swiftforge_display::Rot,
    text: bool,
) {
    let Some(bounds) = paint_bounds(&item.paint) else { return };
    let scale = if canvas.scale > 0.0 { canvas.scale } else { 1.0 };
    // Room for an outline, a shadow or a blur reaching outside the box.
    let pad = 64.0;
    let outer = Rect {
        x: bounds.x - pad,
        y: bounds.y - pad,
        width: bounds.width + 2.0 * pad,
        height: bounds.height + 2.0 * pad,
    };
    let (sin, cos) = rot.angle.sin_cos();
    let turn = |x: f32, y: f32| {
        let dx = x - rot.cx;
        let dy = y - rot.cy;
        (rot.cx + dx * cos - dy * sin, rot.cy + dx * sin + dy * cos)
    };
    let corners = [
        turn(outer.x, outer.y),
        turn(outer.x + outer.width, outer.y),
        turn(outer.x, outer.y + outer.height),
        turn(outer.x + outer.width, outer.y + outer.height),
    ];
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = corners.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = corners.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let x0 = (min_x * scale).floor().max(0.0) as usize;
    // The tile is the op's whole bounding box, even when this canvas is a band:
    // the bilinear sample near a tile edge must see the op, not the band.
    let y0 = (min_y * scale).floor().max(0.0) as usize;
    let x1 = ((max_x * scale).ceil().max(0.0) as usize).min(canvas.width);
    let y1 = ((max_y * scale).ceil().max(0.0) as usize).min(canvas.frame_height);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (tw, th) = (x1 - x0, y1 - y0);
    let mut tile = Canvas::new_scaled(tw, th, scale);
    // Nothing is painted yet, so the tile starts fully transparent: the copy
    // below composites only the pixels the op actually touched.
    tile.set_background([0, 0, 0, 0]);
    let mut shifted = item.clone();
    shift_paint_xy(
        &mut shifted.paint,
        -(x0 as f32) / scale,
        -(y0 as f32) / scale,
    );
    // The destination applies the clip and the damage band, at copy time.
    shifted.clip = None;
    paint_item(&mut tile, &shifted, text);

    for dy in y0..y1 {
        // The tile is the op's box; only the rows this canvas holds are written.
        if dy < canvas.origin_y || dy >= canvas.origin_y + canvas.height {
            continue;
        }
        for dx in x0..x1 {
            // `clip_coverage` carries the damage: a pixel inside no rect of the
            // set reads 0 and is skipped, so the gap between two rects is left
            // alone (ADR 0055 D4).
            let cov = canvas.clip_coverage(dx, dy);
            if cov <= 0.0 {
                continue;
            }
            // The destination pixel's centre, back through the turn, in tile
            // pixels. The inverse of a clockwise turn is the same turn the
            // other way round.
            let px = (dx as f32 + 0.5) / scale;
            let py = (dy as f32 + 0.5) / scale;
            let dxp = px - rot.cx;
            let dyp = py - rot.cy;
            let ux = dxp * cos + dyp * sin;
            let uy = -dxp * sin + dyp * cos;
            let sx = (rot.cx + ux) * scale - x0 as f32 - 0.5;
            let sy = (rot.cy + uy) * scale - y0 as f32 - 0.5;
            if sx <= -1.0 || sy <= -1.0 || sx >= tw as f32 || sy >= th as f32 {
                continue;
            }
            let ua = sx.floor().max(0.0);
            let va = sy.floor().max(0.0);
            let sx0 = (ua as usize).min(tw - 1);
            let sy0 = (va as usize).min(th - 1);
            let sx1 = (sx0 + 1).min(tw - 1);
            let sy1 = (sy0 + 1).min(th - 1);
            let tx = (sx - ua).clamp(0.0, 1.0);
            let ty = (sy - va).clamp(0.0, 1.0);
            let (r, g, b, a) = sample_bilinear(&tile.pixels, tw, sx0, sx1, sy0, sy1, tx, ty);
            if a <= 0.0 {
                continue;
            }
            let idx = canvas.index(dx, dy);
            canvas.blend_premul(idx, r, g, b, a * cov);
        }
    }
}
