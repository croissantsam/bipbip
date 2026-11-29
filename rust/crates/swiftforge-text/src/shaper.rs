//! Shaping abstraction and a deterministic built-in implementation.

/// A shaped run of text: glyph advances and a total width.
#[derive(Debug, Clone)]
pub struct ShapedText {
    pub text: String,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    /// Per-character advance widths (for future glyph-level rendering).
    pub advances: Vec<f32>,
}

/// Anything that can turn a string + font size into measurable text.
pub trait Shaper {
    fn shape(&self, text: &str, font_size: f32) -> ShapedText;
}

/// A deterministic shaper: each glyph advances by a fixed fraction of the font
/// size. Not typographically accurate, but stable and dependency-free, which
/// keeps layout and rendering tests reproducible.
#[derive(Debug, Clone, Copy)]
pub struct BuiltInShaper {
    /// Advance width per glyph as a fraction of font size.
    pub advance_ratio: f32,
}

impl Default for BuiltInShaper {
    fn default() -> Self {
        BuiltInShaper {
            advance_ratio: 0.5,
        }
    }
}

impl Shaper for BuiltInShaper {
    fn shape(&self, text: &str, font_size: f32) -> ShapedText {
        let mut advances = Vec::with_capacity(text.chars().count());
        let mut width = 0.0;
        for ch in text.chars() {
            // Whitespace is narrower; everything else uses the base advance.
            let adv = if ch.is_whitespace() {
                font_size * self.advance_ratio * 0.5
            } else {
                font_size * self.advance_ratio
            };
            advances.push(adv);
            width += adv;
        }
        ShapedText {
            text: text.to_string(),
            width,
            ascent: font_size * 0.8,
            descent: font_size * 0.2,
            advances,
        }
    }
}