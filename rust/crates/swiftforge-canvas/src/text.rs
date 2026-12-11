//! Canvas text: `fillText`, `strokeText` and `measureText`.
//!
//! The shaper is `swiftforge-text`'s — the same one layout uses — so a string
//! measures the same in a canvas and in a page run, fallback fonts included.
//! The ink is one filled (or stroked) block per shaped advance, which is the
//! same approximation `swiftforge-render` paints for page text: this engine has
//! no glyph-outline rasterizer, and a canvas that claimed to paint outlines
//! while the page painted blocks would disagree with its own document.

use std::rc::Rc;

use swiftforge_js::Value;
use swiftforge_text::{FontSpec, PlatformShaper, ShapedText, Shaper};
use tiny_skia::{
    Color, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, Shader, Stroke, Transform,
};

/// A parsed `font` property: the pixel size and the face it names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Font {
    pub(crate) size: f32,
    pub(crate) spec: FontSpec,
}

impl Default for Font {
    fn default() -> Self {
        Font {
            size: 10.0,
            spec: FontSpec::default(),
        }
    }
}

/// Read the CSS `font` shorthand a canvas stores: `[style] [weight] <size>px
/// <family>`.
///
/// The parser is deliberately narrow, like a browser's: a value it cannot read
/// keeps the previous font, so an invalid assignment never paints at size 0.
pub(crate) fn parse_font(value: &str) -> Font {
    let tokens: Vec<&str> = value.split_whitespace().collect();
    let mut font = Font::default();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let lower = token.to_ascii_lowercase();
        if let Some(px) = lower
            .strip_suffix("px")
            .and_then(|n| n.parse::<f32>().ok())
        {
            if px.is_finite() && px > 0.0 {
                font.size = px;
            }
            i += 1;
            break;
        }
        match lower.as_str() {
            "italic" | "oblique" => font.spec.italic = true,
            "bold" | "bolder" => font.spec.weight = 700,
            "lighter" => font.spec.weight = 300,
            "normal" | "small-caps" => {}
            _ => {
                if let Ok(weight) = lower.parse::<f32>() {
                    font.spec.weight = weight.round().clamp(1.0, 1000.0) as u16;
                }
            }
        }
        i += 1;
    }
    if i < tokens.len() {
        font.spec.family = swiftforge_text::parse_font_family(&tokens[i..].join(" "));
    }
    font
}

/// Shape `text` with the engine's shaper at this font.
pub(crate) fn shape(text: &str, font: &Font) -> ShapedText {
    PlatformShaper::default().shape(text, font.size, &font.spec)
}

/// `(width, ascent, descent)` in CSS pixels: what `measureText` reports.
pub(crate) fn measure(text: &str, font: &Font) -> (f32, f32, f32) {
    let shaped = shape(text, font);
    (shaped.width, shaped.ascent, shaped.descent)
}

/// What a text call paints with: the colour and alpha in force, the transform,
/// and the clip.
#[derive(Clone)]
pub(crate) struct TextPaint {
    pub(crate) colour: [f32; 4],
    /// A gradient `fillStyle`/`strokeStyle` when the page assigned one. It
    /// replaces the solid colour, and `alpha` is folded into its stops.
    pub(crate) gradient: Option<Value>,
    pub(crate) alpha: f32,
    pub(crate) line_width: f32,
    pub(crate) transform: [f32; 6],
    pub(crate) clip: Option<Rc<Mask>>,
}

/// One run of text: the string, the font it is shaped in, and the anchors that
/// decide where its box starts.
pub(crate) struct TextRun<'a> {
    pub(crate) text: &'a str,
    pub(crate) font: &'a Font,
    pub(crate) align: &'a str,
    pub(crate) baseline: &'a str,
}

/// Paint `run` at `at`, anchored by its `align` and `baseline`.
///
/// Returns whether any ink was laid down, so the caller only bumps the surface
/// version when the pixels can have changed.
pub(crate) fn draw(
    pixmap: &mut Pixmap,
    paint: &TextPaint,
    run: &TextRun<'_>,
    at: (f32, f32),
    stroke: bool,
) -> bool {
    let Some(path) = ink_path(run, at) else {
        return false;
    };
    let Some(brush) = brush(paint) else {
        return false;
    };
    let m = paint.transform;
    let transform = Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]);
    let mask = paint.clip.as_ref().map(|m| m.as_ref());
    if stroke {
        let stroke = Stroke {
            width: paint.line_width,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &brush, &stroke, transform, mask);
    } else {
        pixmap.fill_path(&path, &brush, FillRule::Winding, transform, mask);
    }
    true
}

/// The ink of `run`: one block per shaped advance, placed by the run's anchors.
/// `None` when there is no ink to lay down, so the caller paints nothing.
fn ink_path(run: &TextRun<'_>, at: (f32, f32)) -> Option<Path> {
    let (x, y) = at;
    if run.text.is_empty() {
        return None;
    }
    let shaped = shape(run.text, run.font);
    let advances = advances(&shaped);
    let width = shaped.width;
    // The ink body sits on the baseline (the ascent above it), the way the
    // software rasterizer paints page text; the descent is leading, not ink.
    let height = shaped.ascent.max(1.0);
    let start_x = match run.align {
        "center" => x - width / 2.0,
        "right" | "end" => x - width,
        _ => x,
    };
    let top = match run.baseline {
        "top" | "hanging" => y,
        "middle" => y - height / 2.0,
        "bottom" | "ideographic" => y - height,
        _ => y - height,
    };
    if !(start_x.is_finite() && top.is_finite() && height.is_finite()) {
        return None;
    }

    let mut builder = PathBuilder::new();
    let mut cx = start_x;
    let mut inked = false;
    for (ch, advance) in run.text.chars().zip(advances) {
        if !ch.is_whitespace() && advance > 0.0 {
            // The same 80%-of-advance block the software rasterizer paints,
            // capped so a wide advance does not smear two glyphs together.
            let glyph_w = (advance * 0.8).min(run.font.size * 0.6).max(0.5);
            let rect = tiny_skia::Rect::from_xywh(cx, top, glyph_w, height.max(1.0));
            if let Some(rect) = rect {
                builder.push_rect(rect);
                inked = true;
            }
        }
        cx += advance;
    }
    if !inked {
        return None;
    }
    builder.finish()
}

/// The brush a text call paints with. A gradient replaces the solid colour, and
/// one with no usable stop paints no ink, which is why this can be `None`.
fn brush(paint: &TextPaint) -> Option<Paint<'_>> {
    let alpha = (paint.colour[3] * paint.alpha).clamp(0.0, 1.0);
    let colour = Color::from_rgba(
        (paint.colour[0] / 255.0).clamp(0.0, 1.0),
        (paint.colour[1] / 255.0).clamp(0.0, 1.0),
        (paint.colour[2] / 255.0).clamp(0.0, 1.0),
        alpha,
    )?;
    let shader = match paint.gradient.as_ref() {
        Some(gradient) => crate::gradient::shader(gradient, alpha)?,
        None => Shader::SolidColor(colour),
    };
    Some(Paint {
        shader,
        anti_alias: true,
        force_hq_pipeline: false,
        blend_mode: tiny_skia::BlendMode::SourceOver,
    })
}

/// One advance per character. A platform shaper may leave the list empty for a
/// very long run, where the total width is still exact; the split is then even
/// and the run keeps its measured width.
fn advances(shaped: &ShapedText) -> Vec<f32> {
    let count = shaped.text.chars().count();
    if shaped.advances.len() == count {
        return shaped.advances.clone();
    }
    if count == 0 {
        return Vec::new();
    }
    vec![shaped.width / count as f32; count]
}
