//! Tiles: the serial paint loop, split by rows across threads.
//!
//! Every paint op computes its coverage from the display list and composites into
//! the one destination pixel it owns; no op reads a pixel another op owns. Split
//! the frame into row bands, give each worker its own buffer, and the pixels are
//! the serial ones exactly — not approximately. There is no second mode.
//!
//! Each worker paints the **whole list** into its band. It cannot skip an op that
//! crosses the band, and it does not need to: clipping to the band is what makes
//! the work smaller. The price is one copy in and one copy out per band, so a
//! frame small enough not to pay for that stays on the serial path.

use std::thread;

use swiftforge_display::DisplayList;

use super::{paint::paint_list, Canvas};

/// Paint the non-text ops of `list` onto `canvas`, using up to `threads` workers.
///
/// The result is identical to [`super::paint_without_text`]: same pixels, same
/// blending order within a pixel. On a frame with a damage rect, each band starts
/// from the destination's own rows, so the damaged path stays exact too.
pub fn paint_without_text_parallel(canvas: &mut Canvas, list: &DisplayList, threads: usize) {
    let threads = threads.max(1).min(canvas.height.max(1));
    // Bands start on a multiple of 8 rows so a gradient's 2x2 or 4x4 sample
    // block keeps the same phase in every band: the serial frame's phase.
    let rows = canvas.height.div_ceil(threads).div_ceil(8) * 8;
    // A turned op is rasterized into a tile of its own and copied back through
    // the inverse turn. That tile reaches past the band a worker holds, so its
    // edges would be sampled against the band instead of the op. Such a frame
    // stays serial: the tiled path is used only where it is provably identical.
    let turned = list
        .items
        .iter()
        .enumerate()
        .any(|(i, _)| list.rotation_at(i).is_some_and(|r| r.angle != 0.0));
    if threads < 2 || rows < 16 || turned {
        super::paint_without_text(canvas, list);
        return;
    }
    let (width, scale, background, damage) = (canvas.width, canvas.scale, canvas.background, canvas.damage);
    let mut bands: Vec<(usize, Canvas)> = Vec::with_capacity(threads);
    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for y0 in (0..canvas.height).step_by(rows) {
            let band_h = rows.min(canvas.height - y0);
            let start = y0 * width * 4;
            // What the destination already holds: a damaged frame paints over the
            // previous pixels, not over the background.
            let initial = canvas.pixels[start..start + band_h * width * 4].to_vec();
            handles.push((
                y0,
                scope.spawn(move || {
                    let mut band = Canvas::band(width, band_h, scale, background, y0);
                    band.damage = damage;
                    band.pixels = initial;
                    paint_list(&mut band, list, false);
                    band
                }),
            ));
        }
        for (y0, handle) in handles {
            let band = handle.join().expect("a paint tile panicked");
            bands.push((y0, band));
        }
    });
    for (y0, band) in bands {
        let start = y0 * width * 4;
        canvas.pixels[start..start + band.pixels.len()].copy_from_slice(&band.pixels);
    }
}

/// Render non-text ops into a fresh canvas, split across `threads` workers.
pub fn render_without_text_parallel(
    list: &DisplayList,
    width: usize,
    height: usize,
    threads: usize,
) -> Canvas {
    render_without_text_scaled_parallel(list, width, height, 1.0, threads)
}

/// Render non-text ops at `scale` device pixels per CSS pixel, split across
/// `threads` workers.
pub fn render_without_text_scaled_parallel(
    list: &DisplayList,
    width: usize,
    height: usize,
    scale: f32,
    threads: usize,
) -> Canvas {
    let mut canvas = Canvas::new_scaled(width, height, scale);
    paint_without_text_parallel(&mut canvas, list, threads);
    canvas
}
