//! A text node's box: its content, broken into lines at the width the box got.

use super::*;

impl<'a> Builder<'a> {
    /// A text node: its own content, broken into lines at the width the box got.
    /// `width <= 0` means "intrinsic" (e.g. a flex item): measure without
    /// wrapping and shrink to the widest line.
    pub(super) fn text_box(&mut self, id: NodeId, ctx: &BoxCtx, mut layout: LayoutBox) -> LayoutBox {
        layout.kind = BoxKind::Text;
        // A text node has no computed style of its own: its case is the one the
        // element around it asks for.
        let transform = self
            .doc
            .node(id)
            .parent()
            .and_then(|parent| self.style(parent))
            .map(TextTransform::from_style)
            .unwrap_or_default();
        let text = transform
            .apply(self.doc.node(id).text().unwrap_or(""))
            .into_owned();
        layout.text = text.clone();
        let measure_w = measure_width(ctx.measure, layout.rect.width);
        let runs = [TextRunSpec {
            start: 0,
            end: text.len(),
            font: ctx.metrics.font.clone(),
            color: ctx.metrics.color,
            font_size: ctx.metrics.font_size,
            letter_spacing: ctx.metrics.text.flow.letter_spacing,
            word_spacing: ctx.metrics.text.flow.word_spacing,
        }];
        layout.lines = self.line_break(
            &text,
            &runs,
            ctx.metrics.font_size,
            ctx.metrics.text.line_height,
            measure_w,
            ctx.metrics.text.flow,
        );
        layout.rect.height = self.text_height(&layout.lines, ctx.metrics.font_size);
        if layout.rect.width <= 0.0 {
            layout.rect.width = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        }
        layout
    }
}
