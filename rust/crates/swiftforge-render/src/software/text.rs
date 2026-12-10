//! Text as the rasterizer sees it: the runs the host shapes, and the
//! deterministic block stand-in this backend draws instead of glyphs.

use swiftforge_display::{Clip, DisplayList, Paint, Rect};

use super::{Canvas, Color};

/// A text run extracted from the display list for host-side shaping.
#[derive(Debug, Clone)]
pub struct TextRun {
    pub x: f32,
    pub baseline_y: f32,
    pub font_size: f32,
    /// The face the host must draw this run with (family, weight, slope).
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    pub text: String,
    /// `letter-spacing` in px: the host shapes the run itself, so it must add
    /// the same tracking the layout measured it with.
    pub letter_spacing: f32,
    /// `word-spacing` in px, added at every word gap.
    pub word_spacing: f32,
    /// The area the run must stay inside (`overflow: hidden` on an ancestor); the
    /// host clips CoreText to it, corners included.
    pub clip: Option<Clip>,
    /// The turn the run is painted with (`transform: rotate()` on it or on an
    /// ancestor). The host shapes the run, so it has to do the turning.
    pub rotation: Option<swiftforge_display::Rot>,
}

fn text_run_of(
    item: &swiftforge_display::DisplayItem,
    rotation: Option<swiftforge_display::Rot>,
) -> Option<TextRun> {
    if let Paint::TextRun {
        x,
        baseline_y,
        font_size,
        font,
        color,
        text,
        letter_spacing,
        word_spacing,
    } = &item.paint
    {
        return Some(TextRun {
            x: *x,
            baseline_y: *baseline_y,
            font_size: *font_size,
            font: font.clone(),
            color: *color,
            text: text.clone(),
            letter_spacing: *letter_spacing,
            word_spacing: *word_spacing,
            clip: item.clip,
            rotation,
        });
    }
    None
}

/// Collect text runs from a display list, in paint order.
pub fn collect_text_runs(list: &DisplayList) -> Vec<TextRun> {
    list.items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| text_run_of(item, list.rotation_at(index)))
        .collect()
}

/// Collect only the text runs a viewport of `width` × `height` CSS pixels can
/// show, in paint order.
///
/// The list is in screen coordinates (scroll baked in), so a run outside the
/// viewport would be clipped away by the host anyway — but shaping it and
/// drawing it is paid per run, which makes a long document's scroll frame cost
/// grow with the document instead of with what is on screen. The run's box is
/// estimated from its baseline and size (generously), and narrowed by its
/// `overflow: hidden` clip when it has one.
pub fn collect_text_runs_in_viewport(list: &DisplayList, width: f32, height: f32) -> Vec<TextRun> {
    list.items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| text_run_of(item, list.rotation_at(index)))
        .filter(|run| run_is_in_viewport(run, width, height))
        .collect()
}

fn run_is_in_viewport(run: &TextRun, width: f32, height: f32) -> bool {
    // Ascenders and descenders are never more than the font size either way.
    let mut top = run.baseline_y - run.font_size * 1.2;
    let mut bottom = run.baseline_y + run.font_size * 0.6;
    let mut left = run.x;
    let mut right = f32::INFINITY;
    if let Some(clip) = run.clip {
        top = top.max(clip.rect.y);
        bottom = bottom.min(clip.rect.y + clip.rect.height);
        left = left.max(clip.rect.x);
        right = right.min(clip.rect.x + clip.rect.width);
    }
    bottom > 0.0 && top < height && right > 0.0 && left < width
}

/// Draw text as a row of filled blocks approximating glyph coverage. This is a
/// deterministic stand-in for real glyph rasterization, sufficient for M1
/// correctness tests and PNG snapshots.
pub(super) fn draw_text(
    canvas: &mut Canvas,
    x: f32,
    baseline_y: f32,
    font_size: f32,
    color: (u8, u8, u8),
    text: &str,
) {
    let advance = font_size * 0.5;
    let glyph_w = (font_size * 0.4).max(1.0);
    let top = baseline_y - font_size * 0.8;
    let c = Color {
        r: color.0,
        g: color.1,
        b: color.2,
    };
    let mut cx = x;
    for ch in text.chars() {
        if ch == ' ' {
            cx += advance * 0.5;
            continue;
        }
        let rect = Rect {
            x: cx,
            y: top,
            width: glyph_w,
            height: font_size * 0.8,
        };
        canvas.fill_rect(&rect, c, 1.0);
        cx += advance;
    }
}
