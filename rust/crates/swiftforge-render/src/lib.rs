//! Software renderer for correctness and testability.
//!
//! Rasterizes a [`DisplayList`] into an RGBA pixel buffer. This is the
//! reference backend; a Metal backend will implement the same interface for
//! production performance. Text is drawn as filled blocks per glyph advance
//! (deterministic, no font dependency) so output is reproducible in tests.

mod software;

pub use software::{render, render_without_text, collect_text_runs, border_stroke_on, Canvas, Color, TextRun, ImageStore, IMAGE_CACHE_BUDGET, IMAGE_CACHE_ENTRIES, cache_image, decode_image, image_cache};