//! Drawing the text a frame reports, for a caller that has no shell.
//!
//! The engine's software rasterizer paints boxes, images and gradients; the
//! glyphs of a text run are drawn by the macOS shell, which builds a `CTLine`
//! from the font the cascade resolved. A harness that compares pictures has no
//! shell, so it draws the frame's own runs here, with the same font the layout
//! measured and the shell would draw.
//!
//! What this does not do, and the caller must not claim otherwise: it ignores a
//! run's clip and its rotation, and `word-spacing`. A test whose picture turns
//! on one of those is not judged by these pixels.

use crate::FontSpec;

/// One run of text to draw into a frame.
pub struct RunToDraw<'a> {
    pub text: &'a str,
    pub font: &'a FontSpec,
    /// The font size the cascade resolved, in CSS pixels.
    pub size: f32,
    /// Extra space after every character, in CSS pixels.
    pub letter_spacing: f32,
    /// The run's colour, opaque.
    pub color: (u8, u8, u8),
    /// Left edge of the run, in CSS pixels from the frame's left edge.
    pub x: f32,
    /// The baseline, in CSS pixels from the frame's top edge.
    pub baseline_y: f32,
}

/// True when this target can draw glyphs at all.
pub const CAN_DRAW_TEXT: bool = cfg!(target_os = "macos");

/// Draw every run into `pixels`, an RGBA frame, first row first.
///
/// Returns false when this target has no text system: the frame keeps its boxes
/// and nothing else, so a caller must not judge glyphs from it.
#[cfg(target_os = "macos")]
pub fn draw_runs(width: usize, height: usize, pixels: &mut [u8], runs: &[RunToDraw<'_>]) -> bool {
    crate::coretext::draw_runs(width, height, pixels, runs)
}

/// Draw every run into `pixels` — impossible here: there is no text system, so
/// the frame keeps its boxes and the answer is false.
#[cfg(not(target_os = "macos"))]
pub fn draw_runs(_width: usize, _height: usize, _pixels: &mut [u8], _runs: &[RunToDraw<'_>]) -> bool {
    false
}
