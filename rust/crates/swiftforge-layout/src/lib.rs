//! Block-flow layout with inline text line breaking.
//!
//! M1 scope: block and inline boxes, margins/padding/border (content-box),
//! text wrapping on word boundaries, and basic width/height resolution.
//! Flexbox, grid, floats and positioning are out of scope and documented in
//! docs/standards/layout.md.

mod geometry;
mod layout_box;
mod tree;

pub use geometry::{Corner, Corners, RadiusLength, RadiusSpec, Rect};
pub use layout_box::{
    BoxKind, Filter, LayoutBox, Origin, Shadow, TextPiece, TextRunSpec, TopLayer,
};
pub use tree::{background_color, layout_document, layout_document_in_viewport};

/// The advance of `text` in one face, tracking included: the number layout
/// itself used to place the run.
///
/// A caret must sit between two characters exactly where the glyphs meet, so the
/// page's edit geometry reads this function instead of measuring on its own.
pub fn measure_run(
    font: &swiftforge_text::FontSpec,
    font_size: f32,
    text: &str,
    letter_spacing: f32,
    word_spacing: f32,
) -> f32 {
    use swiftforge_text::Shaper;
    let shaped = swiftforge_text::PlatformShaper::default().shape(text, font_size, font);
    if letter_spacing == 0.0 && word_spacing == 0.0 {
        return shaped.width;
    }
    let letters = text.chars().count() as f32;
    let spaces = text.chars().filter(|c| *c == ' ').count() as f32;
    shaped.width + letter_spacing * letters + word_spacing * spaces
}

/// The UTF-16 offset a point `x` px from the run's left edge names: the
/// character boundary nearest to the point.
///
/// A point inside a character picks the nearer side, which is what a click on
/// text does in a browser. Offsets are UTF-16 units, as DOM offsets are.
pub fn offset_in_run(
    font: &swiftforge_text::FontSpec,
    font_size: f32,
    text: &str,
    letter_spacing: f32,
    word_spacing: f32,
    x: f32,
) -> usize {
    let mut best = (0usize, f32::INFINITY);
    let mut offset = 0usize;
    for (index, _) in text.char_indices() {
        let width = measure_run(font, font_size, &text[..index], letter_spacing, word_spacing);
        let distance = (width - x).abs();
        if distance < best.1 {
            best = (offset, distance);
        }
        offset += text[index..].chars().next().map(char::len_utf16).unwrap_or(1);
    }
    let end = measure_run(font, font_size, text, letter_spacing, word_spacing);
    if (end - x).abs() < best.1 {
        return offset;
    }
    best.0
}