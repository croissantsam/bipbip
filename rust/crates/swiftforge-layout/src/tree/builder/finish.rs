//! The size and the paint flags a box can only settle once its children are
//! laid out, plus the placeholder a form control draws.

use super::columns;
use super::*;

impl<'a> Builder<'a> {
    /// Close a box: its final size, its columns, whether it paints, its
    /// transform and stacking context, and the text only it can draw.
    pub(super) fn finish_box(
        &mut self,
        id: NodeId,
        ctx: &BoxCtx,
        layout: &mut LayoutBox,
        cursor_y: f32,
    ) {
        self.final_size(id, ctx, layout, cursor_y);
        self.resolve_corners(ctx, layout);
        self.final_columns(ctx, layout);
        self.visibility(ctx, layout);
        self.transform(ctx, layout);
        self.form_control_height(id, layout);
        self.placeholder(id, ctx, layout);
    }

    /// The used height and width: the authored size, else the content's, bounded
    /// by `min-*`/`max-*`.
    fn final_size(&self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox, cursor_y: f32) {
        let sizing = &ctx.metrics.sizing;
        // Explicit height overrides content height. A width plus a ratio gives
        // the height; the ratio also beats an image's intrinsic height, as it
        // does in CSS.
        let content_h = sizing.declared_height.unwrap_or_else(|| match sizing.aspect_ratio {
            Some(ratio) => sizing.width / ratio,
            // Replaced boxes keep the height their content decided: an image its
            // decoded size, a canvas its `height` attribute or CSS size.
            None if self.is_replaced(id) => layout.rect.height,
            None => cursor_y,
        });
        layout.rect.height = content_h.min(sizing.max_height).max(sizing.min_height);
        // Explicit width overrides content/intrinsic width (e.g. width:100%).
        // Percentages resolve against the available width, not the viewport: in
        // an intrinsic (width-0) container `width:100%` is indefinite, not
        // 1280px.
        if let Some(width) = sizing.declared_width {
            layout.rect.width = width;
        }
        // min-width/max-width bound the used width (they beat the authored width,
        // and min wins when the two cross).
        layout.rect.width = layout.rect.width.min(sizing.max_width).max(sizing.min_width);
        // The width may have grown after the text was laid out: a shrink-to-fit
        // button widened by `min-width`, or a box given an explicit width. Give
        // its text box the final content width, or `text-align: center` has no
        // room to move and the label stays at the left edge.
        let content_width = layout.rect.width;
        for child in &mut layout.children {
            if child.kind == BoxKind::Text {
                child.rect.width = child.rect.width.max(content_width);
            }
        }
    }

    /// The `border-radius` corners, resolved against the final border box. A
    /// percentage waits until now because it measures the box itself, and the
    /// arcs are scaled down when two on a side would overrun it.
    fn resolve_corners(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let border_box = layout.border_rect();
        let corners = ctx
            .metrics
            .edges
            .corners
            .resolve(border_box.width, border_box.height);
        layout.border_corners = corners;
        // The one-number users (an overflow clip, a dashed ring) take the
        // largest radius: it never leaves a corner uncovered.
        layout.border_radius = corners.max();
    }

    /// Whether this box is a replaced box: its size comes from its own content,
    /// not from the children layout builds under it.
    fn is_replaced(&self, id: NodeId) -> bool {
        matches!(
            self.doc.node(id).tag(),
            Some("img") | Some("svg") | Some("iframe") | Some("canvas") | Some("video")
        )
    }

    /// Multi-column: how many columns this box asks for, resolved once its
    /// content width is final. The fragmentation itself runs after the children
    /// are positioned (`tree/columns.rs`), because a column's place depends on
    /// the box's content origin. A box with an explicit height is left alone: it
    /// would overflow its columns rather than balance them.
    fn final_columns(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        if ctx.metrics.sizing.declared_height.is_some() || ctx.inline_hidden {
            return;
        }
        let gap = columns::column_gap(&ctx.style, ctx.metrics.font_size, layout.rect.width);
        layout.column_gap = gap;
        layout.columns = columns::column_count(&ctx.style, layout.rect.width, gap)
            .filter(|count| *count >= 2)
            .unwrap_or(0) as u8;
    }

    /// Whether the box paints at all, what `text-overflow` does to it, and what
    /// `clip-path` hides.
    fn visibility(&mut self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        // visibility:hidden — skip painting this box (children may override).
        layout.hidden = ctx.inline_hidden
            || matches!(ctx.style.get("visibility"), Some(Value::Ident(s)) if s.trim() == "hidden");
        // `overflow: hidden` (or `clip`) clips the box's content to its padding
        // box. The children keep their layout, so the clip is a paint-time thing.
        // `auto`/`scroll` only name a scroll container for now (`overflow_mode`).
        layout.overflow = overflow_mode(&ctx.style);
        // `text-overflow` only has an effect on a clipped box, and only on a line
        // that does not wrap: a single line. `flush_inline_text` built the text
        // boxes already, so the ellipsis is applied here, once the box's own
        // overflow is known.
        layout.text_overflow = ctx.metrics.text.overflow;
        if layout.overflow == 1 && layout.text_overflow == 1 && !layout.hidden {
            self.ellipsize_text_children(layout);
        }
        // `clip-path: inset(50%)` (Tailwind's `.sr-only`) clips the box to zero
        // area: none of its text is visible even though the box still exists.
        if let Some(Value::Raw(s)) | Some(Value::Ident(s)) = ctx.style.get("clip-path") {
            if s.replace(' ', "").contains("inset(50%)") {
                layout.hidden = true;
            }
        }
        // Text is laid out in child text boxes, so hiding this box alone would
        // still let them paint: hide the whole subtree.
        if layout.hidden {
            hide_subtree(layout);
        }
    }

    /// The grid tracks, the transform, `opacity` and the stacking context the
    /// transform and the `z-index` decide.
    fn transform(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        // Resolve grid-template-columns and -rows into track specs (px, `fr`
        // weights, and `minmax()` minimums). A row percentage has no definite
        // height to resolve against, so it stays an auto row.
        layout.grid_tracks = parse_grid_tracks(
            ctx.style.get("grid-template-columns"),
            ctx.metrics.font_size,
            ctx.pct_basis,
        );
        layout.grid_row_tracks = parse_grid_tracks(
            ctx.style.get("grid-template-rows"),
            ctx.metrics.font_size,
            0.0,
        );
        let (tx, ty, tx_pct, ty_pct, sx, sy, rotate) = parse_transform(
            ctx.style.get("transform"),
            ctx.metrics.font_size,
            ctx.pct_basis,
        );
        layout.tx = tx;
        layout.ty = ty;
        layout.sx = sx;
        layout.sy = sy;
        layout.tx_pct = tx_pct;
        layout.ty_pct = ty_pct;
        layout.rotate = rotate;
        layout.rotate_origin = parse_transform_origin(&ctx.style, ctx.metrics.font_size);
        layout.opacity = match ctx.style.get("opacity") {
            Some(Value::Number(n)) => *n,
            _ => 1.0,
        };
        // A stacking context paints its whole subtree as one unit, so nothing
        // inside can be lifted past a sibling of the context by its own
        // `z-index`: a positioned box with a `z-index`, an `opacity` below 1, or
        // a `transform`.
        let transformed = tx != 0.0 || ty != 0.0 || sx != 1.0 || sy != 1.0 || rotate != 0.0;
        layout.stacking_context = (ctx.metrics.placement.position != 0
            && ctx.metrics.placement.z_index.is_some())
            || layout.opacity < 1.0
            || transformed;
    }

    /// Form controls with no text content still need a visible box.
    fn form_control_height(&self, id: NodeId, layout: &mut LayoutBox) {
        if layout.rect.height > 0.0 {
            return;
        }
        if matches!(
            self.doc.node(id).tag(),
            Some("input") | Some("button") | Some("textarea") | Some("select")
        ) {
            layout.rect.height = layout.font_size * 1.6;
        }
    }

    /// Render a visible input/textarea's placeholder as muted text inside the
    /// box. Hidden inputs (type=hidden, aria-hidden, display:none) are skipped so
    /// their decoy values are not shown.
    fn placeholder(&mut self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let node = self.doc.node(id);
        let tag = node.tag();
        if tag != Some("input") && tag != Some("textarea") {
            return;
        }
        let is_hidden = node
            .attributes()
            .get("type")
            .map(|t| t.eq_ignore_ascii_case("hidden"))
            .unwrap_or(false)
            || node
                .attributes()
                .get("aria-hidden")
                .map(|v| v == "true")
                .unwrap_or(false)
            || node
                .attributes()
                .get("style")
                .map(|s| s.replace(' ', "").contains("display:none"))
                .unwrap_or(false);
        if is_hidden {
            return;
        }
        // An `<input>` shows its value; a `<textarea>`'s text is its own child
        // text, which the tree already paints. A placeholder is muted and only
        // shows when there is no value.
        let value = if tag == Some("input") {
            node.attributes()
                .get("value")
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        } else {
            None
        };
        let (text, color) = match value {
            Some(value) => (value, layout.color),
            None => {
                let text = node
                    .attributes()
                    .get("placeholder")
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .or_else(|| node.attributes().get("aria-label").map(|s| s.to_string()));
                match text {
                    Some(text) if !text.is_empty() => {
                        // An author `::placeholder { color }` replaces the muted
                        // grey; that grey is only the user agent's default.
                        let colour = ctx
                            .style
                            .get("__placeholder:color")
                            .and_then(|v| v.to_rgb())
                            .unwrap_or((0x80, 0x80, 0x80));
                        (text, colour)
                    }
                    _ => return,
                }
            }
        };
        let avail = (layout.rect.width - 12.0).max(10.0);
        let runs = [TextRunSpec {
            start: 0,
            end: text.len(),
            font: ctx.metrics.font.clone(),
            color,
            font_size: ctx.metrics.font_size,
            letter_spacing: ctx.metrics.text.flow.letter_spacing,
            word_spacing: ctx.metrics.text.flow.word_spacing,
        }];
        layout.lines = self.line_break(
            &text,
            &runs,
            ctx.metrics.font_size,
            ctx.metrics.text.line_height,
            avail,
            ctx.metrics.text.flow,
        );
        layout.text = text;
        layout.color = color;
        let line_height = ctx.metrics.font_size * 1.2;
        let off = ((layout.rect.height - line_height) / 2.0).max(0.0);
        for line in layout.lines.iter_mut() {
            line.y += off;
        }
    }
}
