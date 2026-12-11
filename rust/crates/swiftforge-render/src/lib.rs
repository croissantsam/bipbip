//! Software renderer for correctness and testability.
//!
//! Rasterizes a [`DisplayList`] into an RGBA pixel buffer. This is the
//! reference backend; a Metal backend will implement the same interface for
//! production performance. Text is drawn as filled blocks per glyph advance
//! (deterministic, no font dependency) so output is reproducible in tests.

mod damage;
mod image;
mod rect_set;
mod software;

pub use damage::{first_mismatch, verify_requested};
pub use rect_set::RectSet;

pub use image::{decode_avif, decode_image, decode_svg, is_avif};
pub use software::{render, render_without_text, render_without_text_scaled, paint_without_text,
    paint_tiles, tiled_worker_count, TILED_MIN_AREA,
    paint_without_text_parallel, render_without_text_parallel, render_without_text_scaled_parallel,
    collect_text_runs, collect_text_runs_in_viewport, border_stroke_on, Canvas, Color, TextRun, ImageStore, IMAGE_CACHE_BUDGET, IMAGE_CACHE_ENTRIES, cache_image, image_cache};