use super::*;

impl<'a> Builder<'a> {
    /// Lay out the accumulated inline text as one wrapped text box and advance
    /// the flow cursor past it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flush_inline_text(
        &self,
        layout: &mut LayoutBox,
        buf: &mut String,
        font_size: f32,
        font: &swiftforge_text::FontSpec,
        width: f32,
        color: (u8, u8, u8),
        text_align: u8,
        cursor_y: &mut f32,
    ) {
        if buf.trim().is_empty() {
            buf.clear();
            return;
        }
        let text = std::mem::take(buf);
        let measure_w = if width <= 0.0 { f32::MAX } else { width };
        let lines = self.line_break(&text, font_size, measure_w, font);
        let h = self.text_height(&lines, font_size);
        let max_w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        // Full content width keeps `text-align` centring relative to the box.
        let box_w = if width > 0.0 { width } else { max_w };
        let mut tb = make_text_box(text, lines, box_w, h, font_size, color, font.clone());
        tb.text_align = text_align;
        layout.children.push(tb);
        *cursor_y += h;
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
        let Some(style) = self.style(id) else { return false };
        if style.display() == "none" {
            return true;
        }
        if matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden") {
            return true;
        }
        matches!(style.get("clip-path"), Some(swiftforge_css::Value::Raw(s)) | Some(swiftforge_css::Value::Ident(s)) if s.replace(' ', "").contains("inset(50%)"))
    }

    pub(crate) fn collect_inline(&self, id: NodeId, out: &mut String) {
        match self.doc.node(id).kind() {
            NodeKind::Text => out.push_str(self.doc.node(id).text().unwrap_or("")),
            NodeKind::Element => {
                for &c in self.doc.node(id).children() {
                    self.collect_inline(c, out);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn line_break(
        &self,
        text: &str,
        font_size: f32,
        width: f32,
        font: &swiftforge_text::FontSpec,
    ) -> Vec<LineBox> {
        if text.is_empty() {
            return vec![LineBox { y: 0.0, width: 0.0, start: 0, end: 0, ascent: 0.0 }];
        }
        // Break on whitespace, accumulating the advance of each word (which
        // carries the space that follows it). Then measure every line once, on
        // its whole text: that slice is what gets drawn, so its shaped width is
        // the width that matters — kerning across a line end included.
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        let mut current_width = 0.0;
        for (word, word_start) in split_keep_space(text) {
            let word_end = word_start + word.len();
            let shaped = self.shaper.shape(word, font_size, font);
            match current {
                None => {
                    // A space never starts a line; it belongs to the break.
                    if word.starts_with(|c: char| c.is_whitespace()) {
                        continue;
                    }
                    current = Some((word_start, word_end));
                    current_width = shaped.width;
                }
                Some((start, _)) => {
                    if current_width + shaped.width > width {
                        ranges.push((start, word_start));
                        current = None;
                        current_width = 0.0;
                        if word.starts_with(|c: char| c.is_whitespace()) {
                            continue;
                        }
                        current = Some((word_start, word_end));
                        current_width = shaped.width;
                    } else {
                        current = Some((start, word_end));
                        current_width += shaped.width;
                    }
                }
            }
        }
        if let Some(range) = current {
            ranges.push(range);
        }

        let line_height = font_size * 1.2;
        let mut lines = Vec::with_capacity(ranges.len());
        for (index, (start, end)) in ranges.iter().copied().enumerate() {
            let shaped = self.shaper.shape(&text[start..end], font_size, font);
            lines.push(LineBox {
                y: index as f32 * line_height,
                width: shaped.width,
                start,
                end,
                ascent: shaped.ascent,
            });
        }
        if lines.is_empty() {
            lines.push(LineBox {
                y: 0.0,
                width: 0.0,
                start: 0,
                end: 0,
                ascent: 0.0,
            });
        }
        lines
    }

    pub(crate) fn text_height(&self, lines: &[LineBox], font_size: f32) -> f32 {
        lines.len() as f32 * font_size * 1.2
    }

    pub(crate) fn spacing(&self, style: &ComputedStyle, name: &str, container: f32) -> Spacing {
        let get = |side: &str| -> Option<Value> {
            style.get(&format!("{name}-{side}")).cloned()
        };
        let uniform = style.get(name).cloned();
        let pick = |side: &str| -> f32 {
            get(side)
                .or_else(|| uniform.clone())
                .map(|v| v.to_px(16.0, container))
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
