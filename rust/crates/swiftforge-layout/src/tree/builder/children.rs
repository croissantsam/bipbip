//! The children of a box: inline fragments join one text stream, everything
//! else stacks as its own block box.

use super::*;

/// A grid container's resolved column widths and its named-area matrix, read
/// once per container instead of once per child.
struct GridShape {
    sizes: Vec<f32>,
    areas: Vec<Vec<String>>,
    /// The column gap those sizes leave between them.
    gap: f32,
}

impl GridShape {
    fn empty() -> GridShape {
        GridShape {
            sizes: Vec::new(),
            areas: Vec::new(),
            gap: 0.0,
        }
    }
}

impl<'a> Builder<'a> {
    /// Lay out every child of `id` and return the vertical space they used, with
    /// adjoining margins collapsed.
    pub(super) fn fill_children(&mut self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox) -> f32 {
        let mut cursor_y = 0.0;
        // Consecutive inline fragments (text nodes, spans, links) form one text
        // stream so they wrap together instead of each becoming its own line.
        let mut inline_buf = String::new();
        // Styles of the stretches in `inline_buf`, so a bold span stays bold.
        let mut inline_runs: Vec<TextRunSpec> = Vec::new();
        let block_run = TextRunSpec {
            start: 0,
            end: 0,
            font: ctx.metrics.font.clone(),
            color: ctx.metrics.color,
            font_size: ctx.metrics.font_size,
            letter_spacing: ctx.metrics.text.flow.letter_spacing,
            word_spacing: ctx.metrics.text.flow.word_spacing,
        };
        let block_transform = TextTransform::from_style(&ctx.style);
        // Track widths for grid auto-placement (a grid item is laid out against
        // the tracks it occupies, not the container width: e.g. a
        // `lg:col-span-2` hero panel).
        let grid = if layout.grid_subgrid && ctx.display == "grid" {
            self.subgrid_shape(id, ctx)
        } else {
            self.grid_shape(ctx)
        };
        // A subgrid owns no tracks: it has as many columns as the parent columns
        // it covers, and `position_grid` places its children with that count.
        if layout.grid_subgrid && !grid.sizes.is_empty() {
            layout.grid_columns = grid.sizes.len().max(1) as u32;
            if layout.grid_col_gap <= 0.0 {
                layout.grid_col_gap = grid.gap;
            }
        }
        let mut grid_col = 0usize;
        let child_ids: Vec<NodeId> = self.doc.node(id).children().to_vec();
        for child in child_ids {
            if self.doc.node(child).kind() == NodeKind::Comment {
                continue;
            }
            if self.folds_into_text(child, &ctx.display) {
                // Inline/text child: append to the current text stream.
                self.collect_inline(
                    child,
                    &mut inline_buf,
                    &mut inline_runs,
                    &block_run,
                    block_transform,
                );
                continue;
            }
            self.flush_stream(layout, &mut inline_buf, &mut inline_runs, ctx, &mut cursor_y);
            let (child_avail, next_col) = self.grid_child_width(child, &grid, grid_col, ctx);
            grid_col = next_col;
            let child_box =
                self.build_box(child, child_avail, cursor_y, ctx.pct_basis, ctx.measure);
            cursor_y += self.stack_child(layout, child_box);
        }
        self.flush_stream(layout, &mut inline_buf, &mut inline_runs, ctx, &mut cursor_y);
        self.generated_content(ctx, layout);
        // Intrinsic (max-content) width for flex/grid items built with width<=0.
        // Image boxes have no children to measure; their size was already set
        // from width/height attributes (or the fallback) above.
        if ctx.metrics.sizing.width <= 0.0 && !self.keeps_own_width(id) {
            self.intrinsic_content_width(layout);
        }
        // The last in-flow child's bottom margin still counts towards this
        // box's height: a parent's own bottom margin does not collapse with it
        // yet, so dropping it would under-size the box that holds it.
        if ctx.metrics.sizing.declared_height.is_none() {
            cursor_y += last_child_margin(layout);
        }
        cursor_y
    }

    /// Close the current text stream: break it into lines and advance the flow
    /// cursor past it. The block's own face, colour and flow come from `ctx`.
    fn flush_stream(
        &self,
        layout: &mut LayoutBox,
        buf: &mut String,
        runs: &mut Vec<TextRunSpec>,
        ctx: &BoxCtx,
        cursor_y: &mut f32,
    ) {
        self.flush_inline_text(
            layout,
            buf,
            runs,
            ctx.metrics.font_size,
            ctx.metrics.text.line_height,
            &ctx.metrics.font,
            ctx.measure,
            ctx.metrics.sizing.width,
            ctx.metrics.color,
            ctx.metrics.text.align,
            ctx.metrics.text.flow,
            cursor_y,
        );
    }

    /// Whether a child joins this box's text flow instead of stacking as its own
    /// box: a text node, or a simple inline element (span, link, emphasis) that
    /// holds only inline content.
    ///
    /// Children of flex/grid containers are independent boxes even when their
    /// tag is inline, and a positioned child is out of flow.
    fn folds_into_text(&self, child: NodeId, display: &str) -> bool {
        let node = self.doc.node(child);
        let child_kind = node.kind();
        let child_display = self
            .style(child)
            .map(|s| s.display().to_string())
            .unwrap_or_else(|| "inline".to_string());
        let parent_is_container =
            matches!(display, "flex" | "inline-flex" | "grid" | "inline-grid");
        let child_positioned = matches!(
            self.style(child).and_then(|s| s.get("position")),
            Some(Value::Ident(p))
                if matches!(p.as_str(), "absolute" | "fixed" | "relative" | "sticky")
        );
        child_kind == NodeKind::Text
            || (!parent_is_container
                && !child_positioned
                && child_kind == NodeKind::Element
                && child_display == "inline"
                && node
                    .tag()
                    .map(is_inline_text_tag)
                    .unwrap_or(false)
                && !self.is_hidden_style(child)
                && self.inline_only(child))
    }

    /// The width a child is built at, and the grid column the next one starts
    /// at. A grid container measures its child against the tracks it takes; an
    /// item naming an area is measured across that area's columns.
    fn grid_child_width(
        &self,
        child: NodeId,
        grid: &GridShape,
        grid_col: usize,
        ctx: &BoxCtx,
    ) -> (f32, usize) {
        let grid_sizes = &grid.sizes;
        if grid_sizes.is_empty() {
            return (ctx.metrics.sizing.width, grid_col);
        }
        let cols = grid_sizes.len();
        if let Some((span, start)) = self.grid_area_cells(child, &grid.areas, cols) {
            let take = span.min(cols - start);
            let width = grid_sizes[start..start + take].iter().sum::<f32>()
                + ctx.metrics.grid.col_gap * (take.saturating_sub(1)) as f32;
            // An explicitly placed item does not advance the auto-placement
            // cursor: `position_grid` fills the cells it left free.
            return (width, grid_col);
        }
        let span = parse_grid_span(self.style(child).and_then(|s| s.get("grid-column")))
            .clamp(1, cols as u32) as usize;
        // Wrap exactly as `position_grid` does: an item that does not fit the
        // rest of the row starts the next one, so the width it is measured at
        // here is the width it is finally placed at.
        let mut start = grid_col.min(cols - 1);
        if start + span > cols {
            start = 0;
        }
        let take = span.min(cols - start);
        let width = grid_sizes[start..start + take].iter().sum::<f32>()
            + ctx.metrics.grid.col_gap * (take.saturating_sub(1)) as f32;
        (width, (start + take) % cols)
    }

    /// Push a built child on the box and return the vertical space it takes.
    /// Absolutely and fixed positioned children are out of flow and take none.
    fn stack_child(&self, layout: &mut LayoutBox, child_box: LayoutBox) -> f32 {
        let mut used = 0.0;
        if child_box.position != 2 && child_box.position != 3 {
            // Adjoining vertical margins collapse into one gap: the previous
            // in-flow child's bottom margin replaces this one's top margin
            // instead of adding to it. `position_children` repeats the same rule
            // when it places the boxes, so the height and the positions agree.
            let prev_bottom = layout
                .children
                .iter()
                .rev()
                .find(|c| c.position != 2 && c.position != 3)
                .map(|c| c.margin.bottom);
            let gap = match prev_bottom {
                Some(bottom) => collapse_vertical_margins(bottom, child_box.margin.top),
                None => child_box.margin.top,
            };
            used = gap
                + child_box.rect.height
                + child_box.padding.vertical()
                + child_box.border.vertical();
        }
        layout.children.push(child_box);
        used
    }

    /// The track widths and named areas of a grid container, when it has a
    /// width to split.
    fn grid_shape(&self, ctx: &BoxCtx) -> GridShape {
        if ctx.display != "grid" || ctx.metrics.sizing.width <= 0.0 {
            return GridShape::empty();
        }
        let areas = parse_grid_areas(ctx.style.get("grid-template-areas"));
        let sizes = resolved_track_sizes(
            &parse_grid_tracks(
                ctx.style.get("grid-template-columns"),
                ctx.metrics.font_size,
                ctx.pct_basis,
            ),
            ctx.metrics.grid.columns.max(area_columns(&areas)),
            ctx.metrics.sizing.width,
            ctx.metrics.grid.col_gap,
        );
        GridShape {
            sizes,
            areas,
            gap: ctx.metrics.grid.col_gap,
        }
    }

    /// The columns a `grid-template-columns: subgrid` box takes from its parent
    /// grid.
    ///
    /// The box covers the parent columns its `grid-column` (or its parent area)
    /// names; with neither it covers the one column auto-placement gives it,
    /// which is the same track the parent measured it against. Their specs are
    /// resolved against the width the box itself was given, so a subgrid that
    /// covers every parent track gets exactly the parent's sizes and one that
    /// covers some of them keeps the same `px` and `fr` proportions.
    ///
    /// One level only: a subgrid whose parent is itself a subgrid falls back to
    /// one auto track, because the parent's own columns come from further up the
    /// tree and are not read twice. A `span n` with no start line is read from
    /// column 1, which is the column the engine's auto-placement starts it at.
    fn subgrid_shape(&self, id: NodeId, ctx: &BoxCtx) -> GridShape {
        let Some(parent) = self.doc.node(id).parent() else {
            return GridShape::empty();
        };
        let Some(parent_style) = self.style(parent) else {
            return GridShape::empty();
        };
        if !matches!(parent_style.display(), "grid" | "inline-grid") {
            return GridShape::empty();
        }
        let parent_value = parent_style.get("grid-template-columns");
        let parent_specs = parse_grid_tracks(parent_value, ctx.metrics.font_size, ctx.pct_basis);
        if parent_specs.is_empty() {
            return GridShape::empty();
        }
        let parent_is_subgrid = parent_value
            .map(|value| match value {
                Value::Ident(text) | Value::Raw(text) => text.to_ascii_lowercase().contains("subgrid"),
                _ => false,
            })
            .unwrap_or(false);
        if parent_is_subgrid {
            return GridShape::empty();
        }
        let gap = column_gap(parent_style, ctx.metrics.font_size, ctx.pct_basis).unwrap_or(0.0);
        let parent_areas = parse_grid_areas(parent_style.get("grid-template-areas"));
        let name = grid_area_name(Some(&ctx.style));
        let (start, span) = match area_rect(&parent_areas, &name) {
            Some(area) => (area.column, area.columns),
            None => match ctx.style.get("grid-column") {
                Some(value) => grid_column_start(Some(value)),
                // A bare `subgrid` takes the one column it is placed in.
                None => (0, 1),
            },
        };
        GridShape {
            sizes: subgrid_tracks(&parent_specs, start, span, ctx.metrics.sizing.width, gap),
            areas: parse_grid_areas(ctx.style.get("grid-template-areas")),
            gap,
        }
    }

    /// The column span and start column of an item that names a template area.
    fn grid_area_cells(
        &self,
        child: NodeId,
        areas: &[Vec<String>],
        cols: usize,
    ) -> Option<(usize, usize)> {
        if areas.is_empty() || cols == 0 {
            return None;
        }
        let name = grid_area_name(self.style(child));
        let area = area_rect(areas, &name)?;
        Some((area.columns.clamp(1, cols), area.column.min(cols - 1)))
    }

    /// Whether a box already knows its own width, so its children cannot widen
    /// it.
    fn keeps_own_width(&self, id: NodeId) -> bool {
        matches!(
            self.doc.node(id).tag(),
            Some("img") | Some("svg") | Some("iframe") | Some("video")
        )
    }

    /// The max-content width of a box built with no width available: the widest
    /// child, or the widest line.
    fn intrinsic_content_width(&self, layout: &mut LayoutBox) {
        let child_w = layout
            .children
            .iter()
            .filter(|c| c.position != 2 && c.position != 3)
            .map(|c| {
                c.rect.width
                    + c.padding.horizontal()
                    + c.border.horizontal()
                    + c.margin.horizontal()
            })
            .fold(0.0f32, f32::max);
        let text_w = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        layout.rect.width = child_w.max(text_w);
    }

    /// Generate `::before` / `::after` content as text children.
    fn generated_content(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        for (key, is_before) in [("__before:content", true), ("__after:content", false)] {
            let Some(value) = ctx.style.get(key) else { continue };
            let raw = match value {
                Value::Ident(s) => s.clone(),
                Value::Raw(s) => s.clone(),
                _ => String::new(),
            };
            let text = TextTransform::from_style(&ctx.style)
                .apply(raw.trim().trim_matches('"'))
                .into_owned();
            if text.is_empty() || text == "none" {
                continue;
            }
            let runs = [TextRunSpec {
                start: 0,
                end: text.len(),
                font: ctx.metrics.font.clone(),
                color: ctx.metrics.color,
                font_size: ctx.metrics.font_size,
                letter_spacing: ctx.metrics.text.flow.letter_spacing,
                word_spacing: ctx.metrics.text.flow.word_spacing,
            }];
            let lines = self.line_break(
                &text,
                &runs,
                ctx.metrics.font_size,
                ctx.metrics.text.line_height,
                measure_width(ctx.measure, ctx.metrics.sizing.width),
                ctx.metrics.text.flow,
            );
            let height = self.text_height(&lines, ctx.metrics.font_size);
            let width = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
            let box_ = make_text_box(
                text,
                lines,
                width,
                height,
                ctx.metrics.font_size,
                ctx.metrics.text.line_height,
                ctx.metrics.color,
                ctx.metrics.font.clone(),
            );
            if is_before {
                layout.children.insert(0, box_);
            } else {
                layout.children.push(box_);
            }
        }
    }
}

/// The bottom margin of the last in-flow child: it still counts towards the
/// box's own height, because the parent's own bottom margin does not collapse
/// with it yet.
fn last_child_margin(layout: &LayoutBox) -> f32 {
    layout
        .children
        .iter()
        .rev()
        .find(|c| c.position != 2 && c.position != 3)
        .map(|c| c.margin.bottom)
        .unwrap_or(0.0)
}
