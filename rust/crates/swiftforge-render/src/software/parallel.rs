//! Tiles: the serial paint loop, split by rows across threads.
//!
//! Every paint op computes its coverage from the display list and composites into
//! the one destination pixel it owns. Split the frame into row bands, give each
//! worker its own buffer, and the pixels are the serial ones exactly — not
//! approximately. There is no second mode.
//!
//! Two ops break that rule, and a frame holding either stays serial: a turned box
//! is rasterized into a tile of its own that reaches past its band, and a
//! `backdrop-filter` reads the pixels painted before it, including rows that
//! belong to the next band (`tests/tile_backdrop.rs`).
//!
//! Each worker paints the **whole list** into its band. It cannot skip an op that
//! crosses the band, and it does not need to: clipping to the band is what makes
//! the work smaller. The price is one copy in and one copy out per band, so a
//! frame small enough not to pay for that stays on the serial path.

use std::thread;

use swiftforge_display::{DisplayList, Paint};

use super::{paint::paint_list, Canvas};

/// Paint the non-text ops of `list` onto `canvas`, using up to `threads` workers.
///
/// The result is identical to [`super::paint_without_text`]: same pixels, same
/// blending order within a pixel. On a frame with a damage rect, each band starts
/// from the destination's own rows, so the damaged path stays exact too.
pub fn paint_without_text_parallel(canvas: &mut Canvas, list: &DisplayList, threads: usize) {
    let threads = threads.max(1).min(canvas.height.max(1));
    // A turned op is rasterized into a tile of its own and copied back through
    // the inverse turn. That tile reaches past the band a worker holds, so its
    // edges would be sampled against the band instead of the op. Such a frame
    // stays serial: the tiled path is used only where it is provably identical.
    let turned = list
        .items
        .iter()
        .enumerate()
        .any(|(i, _)| list.rotation_at(i).is_some_and(|r| r.angle != 0.0));
    // A backdrop filter reads pixels painted before it, and its samples reach
    // past the box: across a band boundary that margin belongs to a band this
    // worker does not hold, and would be averaged unpainted. Such a frame stays
    // serial too, for the same reason a turned one does.
    let backdrop = list
        .items
        .iter()
        .any(|item| matches!(item.paint, Paint::BackdropBlur { .. }));
    let (width, scale, background) = (canvas.width, canvas.scale, canvas.background);
    let damage = canvas.damage.clone();
    // Only the damaged rows are copied in and out. Copying the whole frame made a
    // 42x22 px repaint pay for 900 rows: the split then lost to the serial path by
    // 14x at 1x and 19x at 2x (tests/tile_switch.rs), and that was the copy, not
    // the paint.
    let (row0, row1) = match damage.as_ref().and_then(crate::RectSet::bounds) {
        Some(d) => {
            let top = (d.y.max(0.0) as usize).min(canvas.height);
            let bottom = ((d.y + d.height).max(0.0) as usize).min(canvas.height);
            (top, bottom.max(top))
        }
        None => (0, canvas.height),
    };
    if row1 <= row0 {
        return;
    }
    // Bands start on a multiple of 8 rows so a gradient's 2x2 or 4x4 sample block
    // keeps the same phase in every band: the serial frame's phase.
    let rows = (row1 - row0).div_ceil(threads).div_ceil(8) * 8;
    if threads < 2 || rows < 16 || turned || backdrop {
        super::paint_without_text(canvas, list);
        return;
    }
    let mut bands: Vec<(usize, Canvas)> = Vec::with_capacity(threads);
    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for y0 in (row0..row1).step_by(rows) {
            let band_h = rows.min(row1 - y0);
            let start = y0 * width * 4;
            // What the destination already holds: a damaged frame paints over the
            // previous pixels, not over the background.
            let initial = canvas.pixels[start..start + band_h * width * 4].to_vec();
            // Each band takes its own copy: the set is inline and small, and the
            // closure moves what it captures.
            let damage = damage.clone();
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

/// Device pixels below which the split costs more than it saves.
///
/// Measured in `tests/tile_switch.rs` (Apple M4, 10 cores): a 42x22 damage band
/// is 924 px and stays serial, a 120x90 band is 10 800 px and the split is 40 %
/// faster. The break-even sits near 4 000 px; the constant keeps a margin.
pub const TILED_MIN_AREA: usize = 8_192;

/// The worker count the split uses on this machine: one core left to whoever
/// asked for the frame, because the caller holds the rest of the pipeline.
pub fn tiled_worker_count() -> usize {
    let cores = thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    cores.saturating_sub(1).max(2)
}

/// Paint the non-text ops with the cheapest path: serial for a small area, tiles
/// above [`TILED_MIN_AREA`].
///
/// Returns the worker count it used, or `0` for the serial path, so a caller can
/// log the decision instead of guessing it. Pixels are the serial frame's own in
/// both cases.
pub fn paint_tiles(canvas: &mut Canvas, list: &DisplayList) -> usize {
    let area = match canvas.damage.as_ref() {
        Some(d) => d.area(),
        None => canvas.width.saturating_mul(canvas.height),
    };
    if area < TILED_MIN_AREA || canvas.height < 16 {
        super::paint_without_text(canvas, list);
        return 0;
    }
    let workers = tiled_worker_count();
    paint_without_text_parallel(canvas, list, workers);
    workers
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
