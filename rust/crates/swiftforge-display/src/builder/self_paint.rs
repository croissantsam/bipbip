//! The paint ops of one box: its shadows, background, gradients, border,
//! outline, text and nested frame, in CSS painting order.
//!
//! The order of the calls in [`emit_self`] is the order of the ops in the
//! display list, and the display list is the order the pixels land in. Do not
//! reorder them: an op moved above another one repaints the box differently.

use std::collections::HashMap;

use swiftforge_layout::{BoxKind, Corners, LayoutBox, TextPiece};

use super::{to_rect, Clip, DisplayItem, FramePaint, Paint, Rect};

/// Emit `b`'s own paint ops. Children are the caller's business.
pub(super) fn emit_self(
    b: &LayoutBox,
    out: &mut Vec<DisplayItem>,
    frames: &HashMap<u32, FramePaint>,
    clip: Option<Clip>,
    sticky_paint: &mut bool,
) {
    let mut paint = SelfPaint {
        b,
        frames,
        out,
        clip,
        sticky_paint,
    };
    paint.mark_sticky();
    paint.backdrop();
    paint.outer_shadows();
    paint.background();
    paint.gradients();
    paint.inset_shadows();
    paint.border();
    paint.outline();
    paint.text();
    paint.frame();
}

/// One box's own paint, and the list its ops land in.
struct SelfPaint<'a, 'o> {
    b: &'a LayoutBox,
    frames: &'a HashMap<u32, FramePaint>,
    out: &'o mut Vec<DisplayItem>,
    clip: Option<Clip>,
    sticky_paint: &'o mut bool,
}

impl<'a, 'o> SelfPaint<'a, 'o> {
    fn push(&mut self, paint: Paint) {
        self.out.push(DisplayItem {
            node: self.b.node.0,
            clip: self.clip,
            paint,
        });
    }

    /// `backdrop-filter` runs before anything the box paints: it softens the
    /// frame the box is about to sit on, which is what a browser shows.
    fn backdrop(&mut self) {
        let b = self.b;
        if b.hidden || b.backdrop <= 0.0 {
            return;
        }
        self.push(Paint::BackdropBlur {
            rect: to_rect(b.border_rect()),
            corners: b.border_corners,
            blur: b.backdrop,
        });
    }

    /// A sticky box is placed by the scroll offset rather than shifted by it, so
    /// a frame that contains one cannot be recycled by a pixel copy.
    fn mark_sticky(&mut self) {
        if self.b.position == 4 {
            *self.sticky_paint = true;
        }
    }

    /// Outer `box-shadow` layers paint beneath the box, before its background.
    /// The first layer listed is on top, so paint them back to front.
    fn outer_shadows(&mut self) {
        let b = self.b;
        if b.hidden {
            return;
        }
        for shadow in b.shadows.iter().rev().filter(|s| !s.inset) {
            self.push(Paint::BoxShadow {
                rect: to_rect(b.border_rect()),
                corners: b.border_corners,
                dx: shadow.dx,
                dy: shadow.dy,
                blur: shadow.blur,
                spread: shadow.spread,
                color: b.filter.colour((shadow.color.0, shadow.color.1, shadow.color.2)),
                opacity: b.filter.alpha(b.opacity * shadow.color.3),
                inset: false,
            });
        }
    }

    /// Background first (if any).
    fn background(&mut self) {
        let b = self.b;
        let Some((r, g, bl, alpha)) = b.background.filter(|_| !b.hidden) else {
            return;
        };
        self.push(Paint::FillRect {
            rect: to_rect(b.border_rect()),
            color: b.filter.colour((r, g, bl)),
            corners: b.border_corners,
            blur: b.filter.blur,
            opacity: b.filter.alpha(b.opacity * alpha),
        });
    }

    /// `background-image` layers paint over the background colour; the first
    /// layer in the list is on top, so paint them back to front.
    fn gradients(&mut self) {
        let b = self.b;
        if b.hidden {
            return;
        }
        for gradient in b.background_gradients.iter().rev() {
            let mut gradient = gradient.clone();
            // `filter` remaps the stop colours, not the ramp between them: the
            // functions are per-pixel, so remapped stops interpolate to the same
            // pixels as filtering the finished gradient.
            if b.filter.recolours() {
                for stop in &mut gradient.stops {
                    let c = b.filter.colour_f([stop.color[0], stop.color[1], stop.color[2]]);
                    stop.color[0] = c[0];
                    stop.color[1] = c[1];
                    stop.color[2] = c[2];
                }
            }
            if b.filter.opacity < 1.0 {
                for stop in &mut gradient.stops {
                    stop.color[3] *= b.filter.opacity;
                }
            }
            self.push(Paint::Gradient {
                rect: to_rect(b.border_rect()),
                gradient,
                corners: b.border_corners,
                blur: b.filter.blur,
                opacity: b.opacity,
            });
        }
    }

    /// Inset `box-shadow` layers paint over the background and under the border,
    /// inside the padding box — the same box `overflow: hidden` clips to.
    fn inset_shadows(&mut self) {
        let b = self.b;
        if b.hidden {
            return;
        }
        let bw = b.border;
        for shadow in b.shadows.iter().rev().filter(|s| s.inset) {
            self.push(Paint::BoxShadow {
                rect: to_rect(b.padding_rect()),
                corners: b.border_corners.inset(bw.top, bw.right, bw.bottom, bw.left),
                dx: shadow.dx,
                dy: shadow.dy,
                blur: shadow.blur,
                spread: shadow.spread,
                color: b.filter.colour((shadow.color.0, shadow.color.1, shadow.color.2)),
                opacity: b.filter.alpha(b.opacity * shadow.color.3),
                inset: true,
            });
        }
    }

    /// Border ring, above the background and below the content.
    fn border(&mut self) {
        let b = self.b;
        if b.hidden {
            return;
        }
        let bw = b.border;
        let any_side = bw.top > 0.0 || bw.right > 0.0 || bw.bottom > 0.0 || bw.left > 0.0;
        if !any_side {
            return;
        }
        // A side that does not paint carries no color; a transparent one is the
        // harmless stand-in for it.
        let colors = b.border_colors.map(|color| match color {
            Some((r, g, bl, alpha)) => {
                let (r, g, bl) = b.filter.colour((r, g, bl));
                (r, g, bl, b.filter.alpha(alpha))
            }
            None => (0, 0, 0, 0.0),
        });
        self.push(Paint::BorderRect {
            rect: to_rect(b.border_rect()),
            colors,
            corners: b.border_corners,
            blur: b.filter.blur,
            top: bw.top,
            right: bw.right,
            bottom: bw.bottom,
            left: bw.left,
            opacity: b.opacity,
            styles: b.border_styles,
        });
    }

    /// Outline: a ring *outside* the border box, so it is drawn above the border
    /// and outside the box's own `overflow` clip — but inside the clip of an
    /// ancestor, which is what `clip` already is here. It is the border ring of a
    /// rect inflated by `outline-offset + width`, rounded like the box's border,
    /// and no part of layout.
    fn outline(&mut self) {
        let b = self.b;
        if b.hidden || b.outline_width <= 0.0 {
            return;
        }
        let Some((r, g, bl, alpha)) = b.outline_color else {
            return;
        };
        let br = b.border_rect();
        let w = b.outline_width;
        // The band lies between the ring's rect and the same rect inset by
        // `w`, so laying that rect `offset + w` outside the border box puts
        // the band's inner edge exactly `offset` px outside it: the offset is
        // the gap between the border and the ring. A negative offset moves the
        // gap inside the border box, which is where the ring paints then.
        let (r, g, bl) = b.filter.colour((r, g, bl));
        let alpha = b.filter.alpha(alpha);
        let d = b.outline_offset + w;
        // A large negative offset could shrink the rect past zero and invert
        // it; clamping per axis stops at zero width/height instead, so the
        // ring never paints as a mirrored band.
        let grow_x = d.max(-br.width / 2.0);
        let grow_y = d.max(-br.height / 2.0);
        // The ring follows the box's rounded corners: its outer radius is the
        // box's radius grown by the same `offset + width` its rect grows by, so
        // the band's inner edge keeps the border box's radius and the ring stays
        // concentric with the border. A square box stays square — a positive
        // offset must not round a radius-0 box, whatever it does to its edges.
        let ring_corners = if b.border_corners.is_zero() {
            Corners::default()
        } else {
            b.border_corners.grown(b.outline_offset + w, b.outline_offset + w)
        };
        self.push(Paint::BorderRect {
            rect: Rect {
                x: br.x - grow_x,
                y: br.y - grow_y,
                width: br.width + grow_x * 2.0,
                height: br.height + grow_y * 2.0,
            },
            colors: [(r, g, bl, b.filter.alpha(alpha)); 4],
            corners: ring_corners,
            blur: 0.0,
            top: w,
            right: w,
            bottom: w,
            left: w,
            opacity: b.opacity,
            styles: [b.outline_style; 4],
        });
    }

    /// Text lines. One line may paint several runs (a bold span, a link), an
    /// ellipsis where it was cut, and the underline `text-decoration` asks for.
    fn text(&mut self) {
        // The marker belongs to the list item's own box, which holds no line of
        // its text (that is a child box), so it paints before the early return.
        self.marker();
        let b = self.b;
        if b.hidden || (b.kind != BoxKind::Text && b.lines.is_empty()) {
            return;
        }
        for (index, line) in b.lines.iter().enumerate() {
            // `::first-line` and `::first-letter` reach the first line only.
            let first = index == 0;
            // The line's own baseline offset (half-leading, then the ascent);
            // generated content and older boxes fall back to 0.8 em.
            let baseline = b.rect.y
                + line.y
                + if line.baseline > 0.0 {
                    line.baseline
                } else if line.ascent > 0.0 {
                    line.ascent
                } else {
                    b.font_size * 0.8
                };
            let line_x = match b.text_align {
                1 => b.rect.x + (b.rect.width - line.width).max(0.0) / 2.0,
                2 => b.rect.x + (b.rect.width - line.width).max(0.0),
                _ => b.rect.x,
            };
            if line.pieces.is_empty() {
                self.single_run(line.start, line.end, line_x, baseline, first);
            } else {
                self.piece_runs(&line.pieces, line_x, baseline, first);
            }
            if line.ellipsis {
                self.ellipsis(&line.pieces, line_x + line.ellipsis_x, baseline);
            }
            if b.text_decoration {
                self.decoration(line_x, baseline, line.width);
            }
        }
    }

    /// `::marker`: the bullet or number a list item paints in the gutter its
    /// own padding leaves, on the first line's baseline. The box's text is
    /// untouched, so the item keeps its own colour and face.
    fn marker(&mut self) {
        let b = self.b;
        let Some((text, colour)) = &b.marker else {
            return;
        };
        if b.hidden {
            return;
        }
        // The marker hangs a small gap left of the content box, as a browser
        // puts it; a list with no room on the left keeps it inside the box.
        let width = swiftforge_layout::measure_run(&b.font, b.font_size, text, 0.0, 0.0);
        let x = (b.rect.x - width - 8.0).max(0.0);
        let baseline = b.rect.y + b.font_size * 0.8;
        self.push_run(
            x,
            baseline,
            b.font_size,
            b.font.clone(),
            b.filter.colour(*colour),
            text.clone(),
            0.0,
            0.0,
        );
    }

    /// One face for the whole line: the box's own (generated content and any line
    /// that was never split into runs).
    fn single_run(&mut self, start: usize, end: usize, line_x: f32, baseline: f32, first: bool) {
        let b = self.b;
        let Some(text) = visible_slice(&b.text, start, end) else {
            return;
        };
        let colour = self.first_line_colour(b.color, first);
        let mut letter = if first { b.first_letter } else { None };
        let (font, font_size, letter_spacing, word_spacing) = (
            b.font.clone(),
            b.font_size,
            b.letter_spacing,
            b.word_spacing,
        );
        let mut x = line_x;
        for (part, part_colour) in self.run_parts(text, start, colour) {
            self.stretch(
                x,
                baseline,
                font.clone(),
                font_size,
                part_colour,
                letter,
                &part,
                letter_spacing,
                word_spacing,
            );
            x += swiftforge_layout::measure_run(
                &font,
                font_size,
                &part,
                letter_spacing,
                word_spacing,
            );
            letter = None;
        }
    }

    /// One run's text, split where the selected range starts and ends, with the
    /// colour each part paints in. A selected glyph takes the `::selection`
    /// colour when the rule names one; otherwise the run is left whole.
    fn run_parts(
        &self,
        text: &str,
        start: usize,
        colour: (u8, u8, u8),
    ) -> Vec<(String, (u8, u8, u8))> {
        let whole = || vec![(text.to_string(), colour)];
        let (Some((from, to)), Some(selected)) = (self.b.selection_range, self.b.selection_colour)
        else {
            return whole();
        };
        let end = start + text.len();
        if to <= start || from >= end {
            return whole();
        }
        let lo = from.clamp(start, end) - start;
        let hi = to.clamp(start, end) - start;
        let mut parts = Vec::with_capacity(3);
        if lo > 0 {
            parts.push((text[..lo].to_string(), colour));
        }
        if hi > lo {
            parts.push((text[lo..hi].to_string(), selected));
        }
        if hi < text.len() {
            parts.push((text[hi..].to_string(), colour));
        }
        parts
    }

    /// Each stretch in its own face and colour: this is what keeps a bold span
    /// inside a paragraph bold, and a link red.
    fn piece_runs(&mut self, pieces: &[TextPiece], line_x: f32, baseline: f32, first: bool) {
        let b = self.b;
        for (index, piece) in pieces.iter().enumerate() {
            let Some(text) = visible_slice(&b.text, piece.start, piece.end) else {
                continue;
            };
            let colour = self.first_line_colour(piece.color, first);
            // `::first-letter` styles the first letter of the box, which is the
            // first stretch of the first line.
            let mut letter = if first && index == 0 { b.first_letter } else { None };
            let mut x = line_x + piece.x;
            for (part, part_colour) in self.run_parts(text, piece.start, colour) {
                self.stretch(
                    x,
                    baseline,
                    piece.font.clone(),
                    piece.font_size,
                    part_colour,
                    letter,
                    &part,
                    piece.letter_spacing,
                    piece.word_spacing,
                );
                x += swiftforge_layout::measure_run(
                    &piece.font,
                    piece.font_size,
                    &part,
                    piece.letter_spacing,
                    piece.word_spacing,
                );
                letter = None;
            }
        }
    }

    /// Paint one stretch of text, in one or two runs: `::first-letter` splits
    /// its first character off so it can take its own colour.
    #[allow(clippy::too_many_arguments)]
    fn stretch(
        &mut self,
        x: f32,
        baseline: f32,
        font: swiftforge_text::FontSpec,
        font_size: f32,
        colour: (u8, u8, u8),
        letter: Option<(u8, u8, u8)>,
        text: &str,
        letter_spacing: f32,
        word_spacing: f32,
    ) {
        let colour = self.b.filter.colour(colour);
        match letter.map(|c| (c, after_first_char(text))) {
            Some((letter_colour, Some(at))) => {
                let (head, tail) = text.split_at(at);
                self.push_run(
                    x,
                    baseline,
                    font_size,
                    font.clone(),
                    self.b.filter.colour(letter_colour),
                    head.to_string(),
                    letter_spacing,
                    word_spacing,
                );
                if !tail.is_empty() {
                    let advance =
                        swiftforge_layout::measure_run(&font, font_size, head, letter_spacing, word_spacing);
                    self.push_run(
                        x + advance,
                        baseline,
                        font_size,
                        font,
                        colour,
                        tail.to_string(),
                        letter_spacing,
                        word_spacing,
                    );
                }
            }
            _ => self.push_run(
                x,
                baseline,
                font_size,
                font,
                colour,
                text.to_string(),
                letter_spacing,
                word_spacing,
            ),
        }
    }

    /// The colour a stretch of text takes: `::first-line` on the box's first
    /// line, the authored colour everywhere else.
    fn first_line_colour(&self, colour: (u8, u8, u8), first: bool) -> (u8, u8, u8) {
        match first {
            true => self.b.first_line.unwrap_or(colour),
            false => colour,
        }
    }

    /// Push one text run.
    #[allow(clippy::too_many_arguments)]
    fn push_run(
        &mut self,
        x: f32,
        baseline: f32,
        font_size: f32,
        font: swiftforge_text::FontSpec,
        color: (u8, u8, u8),
        text: String,
        letter_spacing: f32,
        word_spacing: f32,
    ) {
        self.push(Paint::TextRun {
            x,
            baseline_y: baseline,
            font_size,
            font,
            color,
            text,
            letter_spacing,
            word_spacing,
        });
    }

    /// `text-overflow: ellipsis` kept a prefix of the line: the `…` paints where
    /// the source text stopped fitting.
    fn ellipsis(&mut self, pieces: &[TextPiece], x: f32, baseline: f32) {
        let b = self.b;
        let (font, font_size, color) = match pieces.last() {
            Some(piece) => (piece.font.clone(), piece.font_size, piece.color),
            None => (b.font.clone(), b.font_size, b.color),
        };
        self.push(Paint::TextRun {
            x,
            baseline_y: baseline,
            font_size,
            font,
            color: b.filter.colour(color),
            text: "…".to_string(),
            letter_spacing: 0.0,
            word_spacing: 0.0,
        });
    }

    /// The rule under a decorated line: 1 px tall, a little wider than the glyphs
    /// at small sizes so it stays visible.
    fn decoration(&mut self, line_x: f32, baseline: f32, line_width: f32) {
        let b = self.b;
        let uw = line_width.max(b.font_size * 0.5);
        self.push(Paint::FillRect {
            rect: Rect {
                x: line_x,
                y: baseline + 1.0,
                width: uw,
                height: 1.0,
            },
            color: b.filter.colour(b.color),
            corners: Corners::default(),
            blur: 0.0,
            opacity: b.filter.alpha(b.opacity),
        });
    }

    /// Nested document of an `<iframe>`, painted inside the frame's content box.
    /// Its canvas was laid out at exactly this size, so it is neither scaled nor
    /// allowed to paint outside the box.
    fn frame(&mut self) {
        let b = self.b;
        if b.hidden || b.kind != BoxKind::Frame {
            return;
        }
        let frames = self.frames;
        let Some(frame) = frames.get(&b.node.0) else {
            return;
        };
        self.push(Paint::Image {
            rect: to_rect(b.rect),
            pixels: frame.pixels.clone(),
            img_width: frame.width,
            img_height: frame.height,
        });
    }
}

/// The byte offset just past the first character of `text`, for the run split
/// `::first-letter` needs. `None` for empty text.
fn after_first_char(text: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    chars.next()?;
    Some(chars.next().map(|(at, _)| at).unwrap_or(text.len()))
}

/// The text a line actually paints: its slice of the box's text, or nothing when
/// the slice is missing or only whitespace.
fn visible_slice(text: &str, start: usize, end: usize) -> Option<&str> {
    match text.get(start..end) {
        Some(t) if !t.trim().is_empty() => Some(t),
        _ => None,
    }
}
