//! Shaping abstraction, the font a run is drawn with, and a deterministic
//! built-in implementation.

/// The font a text run is drawn with: the CSS family resolved to one name, its
/// weight, and its slope.
///
/// This is the whole typographic state the engine understands. It travels with
/// every text run from the cascade to the shell, so layout, the display list and
/// the rasterizer cannot disagree about which face a string is set in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontSpec {
    /// One family name, already resolved from the CSS list ("" = the system UI
    /// font). Generic keywords map to concrete families in [`parse_font_family`].
    pub family: String,
    /// CSS `font-weight`, clamped to 1..=1000. 400 is normal.
    pub weight: u16,
    /// `font-style: italic` or `oblique`.
    pub italic: bool,
}

impl Default for FontSpec {
    fn default() -> Self {
        FontSpec {
            family: String::new(),
            weight: 400,
            italic: false,
        }
    }
}

impl FontSpec {
    /// The face the engine had before fonts were honoured.
    pub fn is_default(&self) -> bool {
        self.family.is_empty() && self.weight == 400 && !self.italic
    }

    /// CoreText's weight trait for this weight: 0.0 at `font-weight: 400`, 0.4 at
    /// 700 (the value the platform calls bold), negative below normal.
    pub fn weight_trait(&self) -> f32 {
        (self.weight as f32 - 400.0) / 750.0
    }

    /// Whether the requested weight asks for a bold face.
    pub fn is_bold(&self) -> bool {
        self.weight >= 600
    }
}

/// Resolve a CSS `font-family` value to the single family this engine will use.
///
/// Only the first entry matters: the engine has no per-glyph family fallback
/// beyond CoreText's own, so honouring a later entry would silently change the
/// face of some glyphs and not others. Generic keywords map to concrete families
/// that ship with macOS; the system keywords map to the system UI font (`""`).
pub fn parse_font_family(value: &str) -> String {
    for entry in value.split(',') {
        let name = entry
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim();
        if name.is_empty() {
            continue;
        }
        return match name.to_ascii_lowercase().as_str() {
            "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "ui-rounded" => {
                String::new()
            }
            "serif" | "ui-serif" => "Times New Roman".to_string(),
            "monospace" | "ui-monospace" => "Menlo".to_string(),
            "cursive" => "Apple Chancery".to_string(),
            "fantasy" => "Papyrus".to_string(),
            _ => name.to_string(),
        };
    }
    String::new()
}

/// Parse a CSS `font-weight` (`normal`, `bold`, `bolder`, `lighter`, or 1..=1000).
pub fn parse_font_weight(value: &str) -> u16 {
    let value = value.trim().to_ascii_lowercase();
    let weight = match value.as_str() {
        "normal" => 400.0,
        // `bolder`/`lighter` are relative to the parent in CSS; the inherited
        // weight is already what layout resolved, so the simple reading stands.
        "bolder" | "bold" => 700.0,
        "lighter" => 300.0,
        _ => value.parse::<f32>().unwrap_or(400.0),
    };
    weight.round().clamp(1.0, 1000.0) as u16
}

/// `font-style: italic` (or `oblique`).
pub fn parse_font_style(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    value == "italic" || value.starts_with("oblique")
}

/// A shaped run of text: glyph advances and a total width.
#[derive(Debug, Clone)]
pub struct ShapedText {
    pub text: String,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    /// Per-character advance widths (for glyph-level rendering and hit-testing).
    /// A platform shaper may leave this empty for a very long run, where the
    /// per-character detail costs far more than it is worth; `width` is exact
    /// either way.
    pub advances: Vec<f32>,
}

/// Anything that can turn a string + font into measurable text.
pub trait Shaper {
    fn shape(&self, text: &str, font_size: f32, font: &FontSpec) -> ShapedText;
}

/// A deterministic shaper: each glyph advances by a fixed fraction of the font
/// size. Not typographically accurate, but stable and dependency-free, which
/// keeps layout and rendering tests reproducible.
///
/// It has a single face, so `font-family` is ignored; bold widens the text by 3%
/// the way a real bold face does, which is enough for layout to reflow when a
/// page asks for `font-weight: bold` on a machine without a text system.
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
    fn shape(&self, text: &str, font_size: f32, font: &FontSpec) -> ShapedText {
        let bold = if font.is_bold() { 1.03 } else { 1.0 };
        let mut advances = Vec::with_capacity(text.chars().count());
        let mut width = 0.0;
        for ch in text.chars() {
            // Whitespace is narrower; everything else uses the base advance.
            let adv = if ch.is_whitespace() {
                font_size * self.advance_ratio * 0.5
            } else {
                font_size * self.advance_ratio
            } * bold;
            advances.push(adv);
            width += adv;
        }
        ShapedText {
            text: text.to_string(),
            width,
            ascent: font_size * 0.8 * bold,
            descent: font_size * 0.2,
            advances,
        }
    }
}
