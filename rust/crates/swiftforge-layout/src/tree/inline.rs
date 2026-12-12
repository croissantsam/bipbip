use super::*;

impl<'a> Builder<'a> {
    /// Lay out the accumulated inline text as one wrapped text box and advance
    /// the flow cursor past it.
    ///
    /// `runs` holds the styled stretches of `buf` (a bold `<span>`, a red link);
    /// layout keeps them through wrapping, so a line can be painted in more than
    /// one face. When it is empty the whole text is drawn in the block's own.
    /// `flow` carries the whitespace/wrapping/letter-spacing settings of the
    /// block those stretches belong to.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flush_inline_text(
        &self,
        layout: &mut LayoutBox,
        buf: &mut String,
        runs: &mut Vec<TextRunSpec>,
        font_size: f32,
        line_height: f32,
        font: &swiftforge_text::FontSpec,
        measure: Measure,
        width: f32,
        color: (u8, u8, u8),
        text_align: u8,
        flow: TextFlow,
        cursor_y: &mut f32,
    ) {
        if buf.trim().is_empty() {
            buf.clear();
            runs.clear();
            return;
        }
        let text = std::mem::take(buf);
        let mut styles = std::mem::take(runs);
        // With no styled stretch, the whole text is one run in the block's face.
        let fallback = TextRunSpec {
            start: 0,
            end: text.len(),
            font: font.clone(),
            color,
            font_size,
            letter_spacing: flow.letter_spacing,
            word_spacing: flow.word_spacing,
        };
        let measure_w = measure_width(measure, width);
        let lines = if styles.is_empty() {
            self.line_break(
                &text,
                std::slice::from_ref(&fallback),
                font_size,
                line_height,
                measure_w,
                flow,
            )
        } else {
            self.line_break(&text, &styles, font_size, line_height, measure_w, flow)
        };
        let h = self.text_height(&lines, font_size);
        let max_w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        // Full content width keeps `text-align` centring relative to the box.
        let box_w = if width > 0.0 { width } else { max_w };
        let mut tb = make_text_box(text, lines, box_w, h, font_size, line_height, color, font.clone());
        tb.runs = styles;
        tb.text_align = text_align;
        tb.letter_spacing = flow.letter_spacing;
        tb.word_spacing = flow.word_spacing;
        layout.children.push(tb);
        *cursor_y += h;
    }

    /// Apply `text-overflow: ellipsis` to the text flow of a clipped box: keep
    /// the longest prefix that fits next to a `…`, and paint the ellipsis after
    /// it. Only a single-line flow is eligible, and the kept run still points at
    /// the source text — its byte offsets are never invented.
    pub(crate) fn ellipsize_text_children(&self, layout: &mut LayoutBox) {
        for child in &mut layout.children {
            if child.kind != BoxKind::Text || child.hidden || child.lines.len() != 1 {
                continue;
            }
            let avail = child.rect.width;
            if avail <= 0.0 { continue; }
            let text = child.text.clone();
            let base = TextRunSpec {
                start: 0,
                end: text.len(),
                font: child.font.clone(),
                color: child.color,
                font_size: child.font_size,
                letter_spacing: child.letter_spacing,
                word_spacing: child.word_spacing,
            };
            let runs: Vec<TextRunSpec> = if child.runs.is_empty() {
                vec![base.clone()]
            } else {
                child.runs.clone()
            };
            let ellipsis_width = self.run_width("…", &base);
            let line = &mut child.lines[0];
            if line.width <= avail { continue; }
            let (start, end) = (line.start, line.end);
            // The longest prefix whose width plus the ellipsis still fits.
            let mut keep = start;
            for (i, c) in text[start..end].char_indices() {
                let candidate = start + i + c.len_utf8();
                if self.measure_between(&text, start, candidate, &runs) + ellipsis_width <= avail {
                    keep = candidate;
                } else {
                    break;
                }
            }
            // A space before the ellipsis reads as a gap; drop it.
            while keep > start {
                let prev = text[start..keep].chars().last().unwrap();
                if prev.is_whitespace() { keep -= prev.len_utf8(); } else { break; }
            }
            let (prefix_width, ascent, descent, pieces) =
                self.line_pieces(&text, start, keep, &runs);
            line.end = keep;
            line.pieces = pieces;
            line.width = prefix_width + ellipsis_width;
            line.ellipsis = true;
            line.ellipsis_x = prefix_width;
            line.ellipsis_width = ellipsis_width;
            line.ascent = ascent.max(line.ascent);
            if line.height < ascent + descent {
                line.height = ascent + descent;
            }
        }
    }

    /// True when a subtree is only text and simple inline elements, so it can
    /// be folded into the parent's text flow without losing any layout.
    pub(crate) fn inline_only(&self, id: NodeId) -> bool {
        for &child in self.doc.node(id).children() {
            let node = self.doc.node(child);
            match node.kind() {
                NodeKind::Text => {}
                NodeKind::Element => {
                    if self.is_hidden_style(child) {
                        return false;
                    }
                    if !node.tag().map(is_inline_text_tag).unwrap_or(false) {
                        return false;
                    }
                    if self
                        .style(child)
                        .map(|s| s.display() != "inline")
                        .unwrap_or(true)
                    {
                        return false;
                    }
                    if !self.inline_only(child) {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Whether an element is painted at all (display:none, visibility:hidden or
    /// `clip-path: inset(50%)`), so its text must not be folded into a parent.
    pub(crate) fn is_hidden_style(&self, id: NodeId) -> bool {
        let Some(style) = self.style(id) else { return false; };
        if style.display() == "none" {
            return true;
        }
        if matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden") {
            return true;
        }
        matches!(style.get("clip-path"), Some(swiftforge_css::Value::Raw(s)) | Some(swiftforge_css::Value::Ident(s)) if s.replace(' ', "").contains("inset(50%)"))
    }

    /// Append a subtree's text to the stream, recording the face and colour each
    /// stretch is drawn with. A text node takes the style of the element around
    /// it, which is how a bold `span` inside a paragraph stays bold.
    pub(crate) fn collect_inline(
        &self,
        id: NodeId,
        out: &mut String,
        runs: &mut Vec<TextRunSpec>,
        inherited: &TextRunSpec,
        transform: TextTransform,
    ) {
        match self.doc.node(id).kind() {
            NodeKind::Text => {
                // The case change happens here, before the run offsets are
                // taken, so line breaking and paint see the same string.
                let text = transform.apply(self.doc.node(id).text().unwrap_or(""));
                let start = out.len();
                out.push_str(&text);
                let end = out.len();
                if end > start {
                    runs.push(TextRunSpec {
                        start,
                        end,
                        font: inherited.font.clone(),
                        color: inherited.color,
                        font_size: inherited.font_size,
                        letter_spacing: inherited.letter_spacing,
                        word_spacing: inherited.word_spacing,
                    });
                }
            }
            NodeKind::Element => {
                let own = self.inline_spec(id, inherited);
                // `text-transform` inherits, so the element's own computed value
                // is what its text keeps, unless it declares another.
                let child_transform = self
                    .style(id)
                    .map(TextTransform::from_style)
                    .unwrap_or(transform);
                for &child in self.doc.node(id).children() {
                    self.collect_inline(child, out, runs, &own, child_transform);
                }
            }
            _ => {}
        }
    }

    /// The style an inline element's text is drawn with: its own computed font,
    /// colour, size and spacing (the cascade has already inherited what it
    /// should), or the parent's when the element has no style.
    fn inline_spec(&self, id: NodeId, inherited: &TextRunSpec) -> TextRunSpec {
        let mut spec = inherited.clone();
        spec.start = 0;
        spec.end = 0;
        if let Some(style) = self.style(id) {
            spec.font_size = style
                .get("font-size")
                .map(|v| v.to_px(inherited.font_size, inherited.font_size))
                .unwrap_or(inherited.font_size);
            spec.font = resolve_font(&style);
            if let Some(rgb) = style.get("color").and_then(|v| v.to_rgb()) {
                spec.color = rgb;
            }
            if let Some(spacing) = style.get("letter-spacing") {
                spec.letter_spacing = spacing.to_px(spec.font_size, 0.0);
            }
            if let Some(spacing) = style.get("word-spacing") {
                spec.word_spacing = spacing.to_px(spec.font_size, 0.0);
            }
        }
        spec
    }

    /// The advance of one stretch of text, tracking and word spacing included.
    fn run_width(&self, text: &str, spec: &TextRunSpec) -> f32 {
        let shaped = self.shaper.shape(text, spec.font_size, &spec.font).width;
        if spec.letter_spacing == 0.0 && spec.word_spacing == 0.0 {
            return shaped;
        }
        let mut chars = 0usize;
        let mut spaces = 0usize;
        for c in text.chars() {
            chars += 1;
            if c.is_whitespace() {
                spaces += 1;
            }
        }
        // Tracking follows every character, the last included — the way browsers
        // add it — so the widths of neighbouring runs simply add up.
        shaped + spec.letter_spacing * chars as f32 + spec.word_spacing * spaces as f32
    }

    /// Break `text` into lines at `width`, keeping each stretch's own face.
    /// `font_size` is the box's own size, which sets the line spacing; `flow`
    /// decides where breaks are allowed at all (`white-space`) and whether a
    /// word that cannot fit may be cut (`overflow-wrap`/`word-break`).
    pub(crate) fn line_break(
        &self,
        text: &str,
        runs: &[TextRunSpec],
        font_size: f32,
        line_height: f32,
        width: f32,
        flow: TextFlow,
    ) -> Vec<LineBox> {
        if text.is_empty() {
            return vec![empty_line()];
        }
        let ranges = self.break_ranges(text, runs, width, flow);

        // `normal` line spacing is 1.2 em of the box's own font. A line whose
        // content is taller than that (a bigger run inside the paragraph) grows
        // to hold it, so two lines can never overlap.
        let normal = font_size * 1.2;
        let mut lines = Vec::with_capacity(ranges.len());
        let mut y = 0.0;
        for (start, end) in ranges.iter().copied() {
            let (line_width, ascent, descent, pieces) = self.line_pieces(text, start, end, runs);
            let content = ascent + descent;
            let height = (if line_height > 0.0 { line_height } else { normal }).max(content);
            lines.push(LineBox {
                y,
                height,
                width: line_width,
                // Half-leading above, then the ascent: the baseline sits where
                // the font puts it, centred in the extra space `line-height` adds.
                baseline: (height - content) / 2.0 + ascent,
                start,
                end,
                ascent,
                pieces,
                ellipsis: false,
                ellipsis_x: 0.0,
                ellipsis_width: 0.0,
            });
            y += height;
        }
        if lines.is_empty() {
            lines.push(empty_line());
        }
        lines
    }

    /// The byte ranges each painted line covers, honouring `white-space` and
    /// `overflow-wrap`. Newline characters themselves are never inside a range,
    /// so they start a line instead of being drawn as a glyph.
    fn break_ranges(
        &self,
        text: &str,
        runs: &[TextRunSpec],
        width: f32,
        flow: TextFlow,
    ) -> Vec<(usize, usize)> {
        match flow.white_space {
            WhiteSpace::NoWrap => {
                // One line: leading and trailing whitespace collapse away.
                let start = text.len() - text.trim_start().len();
                let end = text.trim_end().len();
                if end > start {
                    vec![(start, end)]
                } else {
                    Vec::new()
                }
            }
            WhiteSpace::Pre => {
                // Every newline is a hard break and nothing wraps.
                let mut out = Vec::new();
                let mut base = 0usize;
                for part in text.split('\n') {
                    out.push((base, base + part.len()));
                    base += part.len() + 1;
                }
                out
            }
            WhiteSpace::Normal => self.wrap_collapsed(text, runs, width, 0, text.len(), flow.break_words),
            WhiteSpace::PreLine | WhiteSpace::PreWrap => {
                // Newlines are hard breaks; `pre-wrap` also keeps the spaces and
                // may break the line at one of them.
                let preserve = flow.white_space == WhiteSpace::PreWrap;
                let mut out = Vec::new();
                let mut base = 0usize;
                for part in text.split('\n') {
                    let end = base + part.len();
                    if end == base {
                        // A blank line still takes a line's height.
                        out.push((base, base));
                    } else if preserve {
                        out.extend(self.wrap_preserved(text, runs, width, base, end, flow.break_words));
                    } else {
                        out.extend(self.wrap_collapsed(text, runs, width, base, end, flow.break_words));
                    }
                    base = end + 1;
                }
                out
            }
        }
    }

    /// Wrap `text[start..end]` the way `white-space: normal` does: whitespace
    /// collapses and a line breaks at a word boundary. A word wider than the
    /// line is broken character by character when `break_words` is set.
    fn wrap_collapsed(
        &self,
        text: &str,
        runs: &[TextRunSpec],
        width: f32,
        start: usize,
        end: usize,
        break_words: bool,
    ) -> Vec<(usize, usize)> {
        let slice = &text[start..end];
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        let mut current_width = 0.0;
        for (word, offset) in split_keep_space(slice) {
            let word_start = start + offset;
            let word_end = word_start + word.len();
            let word_width = self.measure_between(text, word_start, word_end, runs);
            let is_space = word.starts_with(|c: char| c.is_whitespace());
            if break_words && !is_space && word_width > width && width < f32::MAX {
                if let Some(range) = current.take() {
                    ranges.push(range);
                }
                let pieces = self.break_long_word(text, word_start, word_end, runs, width);
                let last = pieces.len().saturating_sub(1);
                for (i, (s, e)) in pieces.into_iter().enumerate() {
                    if i == last {
                        current = Some((s, e));
                        current_width = self.measure_between(text, s, e, runs);
                    } else {
                        ranges.push((s, e));
                    }
                }
                continue;
            }
            match current {
                None => {
                    // A space never starts a line; it belongs to the break.
                    if is_space {
                        continue;
                    }
                    current = Some((word_start, word_end));
                    current_width = word_width;
                }
                Some((line_start, _)) => {
                    if current_width + word_width > width {
                        ranges.push((line_start, word_start));
                        current = None;
                        current_width = 0.0;
                        if is_space {
                            continue;
                        }
                        current = Some((word_start, word_end));
                        current_width = word_width;
                    } else {
                        current = Some((line_start, word_end));
                        current_width += word_width;
                    }
                }
            }
        }
        if let Some(range) = current {
            ranges.push(range);
        }
        ranges
    }

    /// Wrap `text[start..end]` the way `white-space: pre-wrap` does: the spaces
    /// are part of the text, so they take room and a line may break at one of
    /// them.
    fn wrap_preserved(
        &self,
        text: &str,
        runs: &[TextRunSpec],
        width: f32,
        start: usize,
        end: usize,
        break_words: bool,
    ) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        let mut current_width = 0.0;
        let mut at = start;
        while at < end {
            let space = text[at..]
                .chars()
                .next()
                .map(|c| c.is_whitespace())
                .unwrap_or(false);
            let mut chunk_end = at;
            for (i, c) in text[at..end].char_indices() {
                if c.is_whitespace() != space {
                    break;
                }
                chunk_end = at + i + c.len_utf8();
            }
            let w = self.measure_between(text, at, chunk_end, runs);
            if let Some((line_start, _)) = current {
                if current_width + w > width {
                    ranges.push((line_start, at));
                    current = None;
                    current_width = 0.0;
                }
            }
            if break_words && !space && w > width && width < f32::MAX {
                if let Some(range) = current.take() {
                    ranges.push(range);
                }
                let pieces = self.break_long_word(text, at, chunk_end, runs, width);
                let last = pieces.len().saturating_sub(1);
                for (i, (s, e)) in pieces.into_iter().enumerate() {
                    if i == last {
                        current = Some((s, e));
                        current_width = self.measure_between(text, s, e, runs);
                    } else {
                        ranges.push((s, e));
                    }
                }
            } else {
                current = match current {
                    Some((line_start, _)) => Some((line_start, chunk_end)),
                    None => Some((at, chunk_end)),
                };
                current_width += w;
            }
            at = chunk_end;
        }
        if let Some(range) = current {
            ranges.push(range);
        }
        ranges
    }

    /// Cut a word that cannot fit into chunks the line can hold.
    fn break_long_word(
        &self,
        text: &str,
        start: usize,
        end: usize,
        runs: &[TextRunSpec],
        width: f32,
    ) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut chunk_start = start;
        for (i, c) in text[start..end].char_indices() {
            let char_start = start + i;
            let char_end = char_start + c.len_utf8();
            if char_end <= chunk_start {
                continue;
            }
            let w = self.measure_between(text, chunk_start, char_end, runs);
            // Only cut when the chunk already holds something: a single
            // character wider than the line has nowhere better to go.
            if w > width && char_start > chunk_start {
                out.push((chunk_start, char_start));
                chunk_start = char_start;
            }
        }
        if chunk_start < end {
            out.push((chunk_start, end));
        }
        out
    }

    /// Split a byte range at the run boundaries inside it.
    fn split_by_runs<'r>(
        &self,
        start: usize,
        end: usize,
        runs: &'r [TextRunSpec],
    ) -> Vec<(usize, usize, &'r TextRunSpec)> {
        let mut out = Vec::new();
        let mut at = start;
        while at < end {
            let spec = match runs.iter().find(|run| run.start <= at && at < run.end) {
                Some(spec) => spec,
                // A stretch no run claims (a gap between folded fragments) is
                // drawn like the text before it.
                None => runs.last().expect("a text box always has a run to draw with"),
            };
            let mut piece_end = spec.end.clamp(at, end);
            if piece_end == at {
                piece_end = end;
            }
            out.push((at, piece_end, spec));
            at = piece_end;
        }
        out
    }

    /// The width of `text[start..end]`, honouring the face of every run it spans.
    pub(crate) fn measure_between(
        &self,
        text: &str,
        start: usize,
        end: usize,
        runs: &[TextRunSpec],
    ) -> f32 {
        let mut width = 0.0;
        for (piece_start, piece_end, spec) in self.split_by_runs(start, end, runs) {
            width += self.run_width(&text[piece_start..piece_end], spec);
        }
        width
    }

    /// Measure a line and split it into drawable pieces, one per run.
    fn line_pieces(
        &self,
        text: &str,
        start: usize,
        end: usize,
        runs: &[TextRunSpec],
    ) -> (f32, f32, f32, Vec<TextPiece>) {
        if end <= start {
            return (0.0, 0.0, 0.0, Vec::new());
        }
        let parts = self.split_by_runs(start, end, runs);
        // A line in one run is measured whole: kerning across it stays the
        // shaper's, exactly as before styled runs existed.
        if parts.len() == 1 {
            let (_, _, spec) = parts[0];
            let shaped = self
                .shaper
                .shape(&text[start..end], spec.font_size, &spec.font);
            let width = self.run_width(&text[start..end], spec);
            let piece = TextPiece {
                start,
                end,
                x: 0.0,
                width,
                font: spec.font.clone(),
                color: spec.color,
                font_size: spec.font_size,
                letter_spacing: spec.letter_spacing,
                word_spacing: spec.word_spacing,
            };
            return (width, shaped.ascent, shaped.descent, vec![piece]);
        }
        let mut pieces = Vec::with_capacity(parts.len());
        let mut x = 0.0;
        let mut ascent = 0.0f32;
        let mut descent = 0.0f32;
        for (piece_start, piece_end, spec) in parts {
            let shaped = self
                .shaper
                .shape(&text[piece_start..piece_end], spec.font_size, &spec.font);
            let width = self.run_width(&text[piece_start..piece_end], spec);
            ascent = ascent.max(shaped.ascent);
            descent = descent.max(shaped.descent);
            pieces.push(TextPiece {
                start: piece_start,
                end: piece_end,
                x,
                width,
                font: spec.font.clone(),
                color: spec.color,
                font_size: spec.font_size,
                letter_spacing: spec.letter_spacing,
                word_spacing: spec.word_spacing,
            });
            x += width;
        }
        (x, ascent, descent, pieces)
    }

    /// The text box's height: its lines' own heights, added up.
    pub(crate) fn text_height(&self, lines: &[LineBox], font_size: f32) -> f32 {
        let sum: f32 = lines.iter().map(|line| line.height).sum();
        if sum > 0.0 {
            sum
        } else {
            lines.len() as f32 * font_size * 1.2
        }
    }

    /// Break a text box again, line by line, where each line's room comes from
    /// `width_at(top_of_line)`.
    ///
    /// The build stage wraps a box at the one width it had. A float takes part
    /// of some lines' room and not others (`tree/floats.rs`), so the box is
    /// re-broken one line at a time: the first line of the remaining text is
    /// taken, the cursor moves past it, and the next width is asked for.
    pub(crate) fn rebreak_text(&self, tb: &mut LayoutBox, width_at: &dyn Fn(f32) -> f32) {
        if tb.kind != BoxKind::Text || tb.text.is_empty() {
            return;
        }
        let runs: Vec<TextRunSpec> = if tb.runs.is_empty() {
            vec![TextRunSpec {
                start: 0,
                end: tb.text.len(),
                font: tb.font.clone(),
                color: tb.color,
                font_size: tb.font_size,
                letter_spacing: tb.letter_spacing,
                word_spacing: tb.word_spacing,
            }]
        } else {
            let mut runs = tb.runs.clone();
            runs.sort_by_key(|run| run.start);
            runs
        };
        // A text box keeps no `white-space` of its own; ordinary wrapping with
        // a breakable long word is what the box was given around a float.
        let flow = TextFlow {
            white_space: WhiteSpace::Normal,
            break_words: true,
            letter_spacing: tb.letter_spacing,
            word_spacing: tb.word_spacing,
        };
        let normal = tb.font_size * 1.2;
        let mut lines: Vec<LineBox> = Vec::new();
        let mut start = 0usize;
        let mut y = 0.0f32;
        while start < tb.text.len() && lines.len() < 4096 {
            let width = width_at(y);
            let tail = &tb.text[start..];
            let tail_runs = shifted_runs(&runs, start, tb.text.len());
            let ranges = self.break_ranges(tail, &tail_runs, width, flow);
            let Some(&(first, last)) = ranges.first() else {
                break;
            };
            let (from, to) = (start + first, start + last);
            if to <= from {
                break;
            }
            let (line_width, ascent, descent, pieces) = self.line_pieces(&tb.text, from, to, &runs);
            let content = ascent + descent;
            let height = (if tb.line_height > 0.0 { tb.line_height } else { normal }).max(content);
            lines.push(LineBox {
                y,
                height,
                width: line_width,
                baseline: (height - content) / 2.0 + ascent,
                start: from,
                end: to,
                ascent,
                pieces,
                ellipsis: false,
                ellipsis_x: 0.0,
                ellipsis_width: 0.0,
            });
            y += height;
            start = to;
        }
        if lines.is_empty() {
            return;
        }
        tb.rect.height = y;
        tb.lines = lines;
    }

    pub(crate) fn spacing(
        &self,
        style: &ComputedStyle,
        name: &str,
        font_size: f32,
        container: f32,
    ) -> Spacing {
        let get = |side: &str| -> Option<Value> {
            style.get(&format!("{name}-{side}")).cloned()
        };
        let uniform = style.get(name).cloned();
        let pick = |side: &str| -> f32 {
            get(side)
                .or_else(|| uniform.clone())
                // `em` is the element's own font size, so the user agent's
                // `0.67em` heading margin scales with the heading.
                .map(|v| v.to_px(font_size, container))
                .unwrap_or(0.0)
        };
        Spacing {
            top: pick("top"),
            right: pick("right"),
            bottom: pick("bottom"),
            left: pick("left"),
        }
    }
}

/// `runs` clipped to `from..to` and shifted so their offsets start at 0: what
/// the breaker sees when it is handed the rest of a text.
fn shifted_runs(runs: &[TextRunSpec], from: usize, to: usize) -> Vec<TextRunSpec> {
    runs.iter()
        .filter_map(|run| {
            let start = run.start.max(from);
            let end = run.end.min(to);
            if end <= start {
                return None;
            }
            let mut clipped = run.clone();
            clipped.start = start - from;
            clipped.end = end - from;
            Some(clipped)
        })
        .collect()
}

/// A line with no text: what a whitespace-only flow keeps for its height.
fn empty_line() -> LineBox {
    LineBox {
        y: 0.0,
        height: 0.0,
        width: 0.0,
        baseline: 0.0,
        start: 0,
        end: 0,
        ascent: 0.0,
        pieces: Vec::new(),
        ellipsis: false,
        ellipsis_x: 0.0,
        ellipsis_width: 0.0,
    }
}
