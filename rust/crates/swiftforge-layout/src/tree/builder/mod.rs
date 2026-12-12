//! Layout box construction: a DOM node and its computed style become one
//! `LayoutBox`.
//!
//! `build_box` reads as the box model, in order: the nodes that get no box, the
//! two passes an intrinsic width keyword needs, the scalar values the style
//! answers (`metrics`), the box itself, the boxes whose content is not their
//! children (`replaced`), the children (`children`), and the size and paint
//! flags that depend on everything before them (`finish`). A text node has its
//! own step (`text`).

mod children;
mod finish;
mod metrics;
mod replaced;
mod text;

use super::columns;
use super::*;

pub(super) use metrics::Metrics;

/// The space and the pass a box is built in, carried into
/// [`Builder::intrinsic_probe`].
struct Probe {
    avail_width: f32,
    y: f32,
    pct_basis: f32,
    measure: Measure,
}

/// What `build_box` resolved before it builds anything: the style with its
/// physical aliases applied, the display keyword, the space the box is given,
/// and every scalar that style answers.
pub(super) struct BoxCtx {
    pub style: ComputedStyle,
    pub display: String,
    pub avail_width: f32,
    pub pct_basis: f32,
    pub measure: Measure,
    pub inline_hidden: bool,
    pub metrics: Metrics,
}

impl BoxCtx {
    /// `display: none`: no size and no paint, but the box keeps the face and
    /// colour it would have used.
    fn hidden_box(&self, id: NodeId) -> LayoutBox {
        let mut layout = LayoutBox::blank(id);
        layout.font_size = self.metrics.font_size;
        layout.font = self.metrics.font.clone();
        layout.color = self.metrics.color;
        layout
    }
}

impl<'a> Builder<'a> {
    pub(crate) fn style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&id)
    }

    /// Build a layout box for `id` with the given available content width.
    /// Returns the box with its content rect positioned at (0,0) relative to
    /// its own top-left; the parent positions it.
    pub(crate) fn build_box(
        &mut self,
        id: NodeId,
        avail_width: f32,
        y: f32,
        pct_basis: f32,
        measure: Measure,
    ) -> LayoutBox {
        let inline_hidden = self.hides_inline(id);
        // Hide non-visual elements so their (raw) text content is not rendered.
        if self.has_no_box(id, inline_hidden) {
            return LayoutBox::blank(id);
        }
        // Logical properties are resolved here, once, before any size or offset
        // is read: `inline-size` becomes `width` (`height` in a vertical mode)
        // and the rest of layout only sees physical names.
        let style = logical::with_physical_aliases(self.style(id).cloned().unwrap_or_default());
        let display = style.display().to_string();
        let probe = Probe { avail_width, y, pct_basis, measure };
        if let Some(box_) = self.intrinsic_probe(id, &style, &probe) {
            return box_;
        }
        let metrics = self.metrics(id, &style, avail_width);
        let ctx = BoxCtx {
            style,
            display,
            avail_width,
            pct_basis,
            measure,
            inline_hidden,
            metrics,
        };
        // display:none removes the box from layout entirely.
        if ctx.display == "none" {
            return ctx.hidden_box(id);
        }
        let mut layout = self.element_box(id, &ctx);
        if self.doc.node(id).kind() == NodeKind::Text {
            return self.text_box(id, &ctx, layout);
        }
        self.apply_replaced(id, &ctx, &mut layout);
        // Tables place their rows and cells themselves, in two dimensions, and a
        // flex container places its children along one axis.
        if matches!(ctx.display.as_str(), "table" | "inline-table") {
            return self.build_table(
                id,
                &ctx.style,
                ctx.metrics.sizing.width,
                ctx.metrics.font_size,
                &layout,
                ctx.pct_basis,
            );
        }
        if matches!(ctx.display.as_str(), "flex" | "inline-flex") {
            return self.build_flex(
                id,
                &ctx.style,
                ctx.metrics.sizing.width,
                ctx.metrics.font_size,
                &layout,
                ctx.pct_basis,
            );
        }
        let cursor_y = self.fill_children(id, &ctx, &mut layout);
        // `::first-line` and `::first-letter` style the element's text, and that
        // text lives in a child text box: the box that paints the glyphs is the
        // one that must carry the colours.
        Builder::inherit_pseudo(&mut layout);
        self.finish_box(id, &ctx, &mut layout, cursor_y);
        layout
    }

    /// An intrinsic keyword is not a length, so it takes two passes: measure the
    /// content at an intrinsic width, then lay the box out at the width that
    /// measurement chose. `intrinsic_done` marks the node being rebuilt, so the
    /// measuring pass cannot recurse into itself.
    fn intrinsic_probe(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        probe: &Probe,
    ) -> Option<LayoutBox> {
        if probe.measure != Measure::Line
            || probe.avail_width <= 0.0
            || self.intrinsic_done.contains(&id)
        {
            return None;
        }
        let kind = intrinsic_width(style)?;
        // No width available in the measuring pass, so the run is not broken at
        // all unless the mode says to break at every word.
        let measured = self.build_box(id, 0.0, probe.y, probe.pct_basis, kind.measure());
        let edges =
            measured.margin.horizontal() + measured.padding.horizontal() + measured.border.horizontal();
        let used = match kind {
            IntrinsicWidth::Min | IntrinsicWidth::Max => measured.rect.width,
            // `fit-content` is `max-content` clamped to the line: a box never
            // exceeds the space its containing block offers.
            IntrinsicWidth::Fit => measured.rect.width.min((probe.avail_width - edges).max(0.0)),
        };
        self.intrinsic_done.insert(id);
        let box_ = self.build_box(id, used + edges, probe.y, probe.pct_basis, Measure::Line);
        self.intrinsic_done.remove(&id);
        Some(box_)
    }

    /// `style="display:none"` written on the node itself.
    fn hides_inline(&self, id: NodeId) -> bool {
        self.doc.node(id).attributes().get("style")
            .map(|s| { let s = s.replace(' ', ""); s.contains("display:none") })
            .unwrap_or(false)
    }

    /// Neither a `display:none` node nor a non-visual element (`script`, `head`,
    /// `template`, ...) gets a box: the DOM keeps it, layout does not.
    fn has_no_box(&self, id: NodeId, inline_hidden: bool) -> bool {
        match self.doc.node(id).tag() {
            Some(tag) => {
                inline_hidden
                    || matches!(tag, "script" | "style" | "noscript" | "head" | "meta" | "link" | "title" | "template")
            }
            None => false,
        }
    }

    /// The box a node starts as: the paint chrome and box model its style asks
    /// for, with no child and no final size yet.
    fn element_box(&mut self, id: NodeId, ctx: &BoxCtx) -> LayoutBox {
        let mut layout = LayoutBox::blank(id);
        layout.kind = if ctx.display == "grid" || ctx.display == "inline-grid" {
            BoxKind::Grid
        } else if ctx.display == "block" || ctx.display == "inline-block" {
            BoxKind::Block
        } else {
            BoxKind::Inline
        };
        layout.rect.width = ctx.metrics.sizing.width;
        layout.image_src = self.image_source(id);
        self.apply_chrome(ctx, &mut layout);
        layout.object_fit = ctx.metrics.replaced.fit;
        layout.object_position = ctx.metrics.replaced.position;
        self.apply_box_model(ctx, &mut layout);
        self.apply_flex_item(ctx, &mut layout);
        self.apply_text_style(ctx, &mut layout);
        self.apply_grid(ctx, &mut layout);
        self.apply_placement(ctx, &mut layout);
        layout
    }

    /// Hand an element's `::first-line`/`::first-letter` colours down to the text
/// boxes it holds. A descendant that names its own pseudo-element keeps its own
/// colour, because it already carries one.
fn inherit_pseudo(parent: &mut LayoutBox) {
    let (first_line, first_letter) = (parent.first_line, parent.first_letter);
    let (selection_colour, selection_background) =
        (parent.selection_colour, parent.selection_background);
    if first_line.is_none()
        && first_letter.is_none()
        && selection_colour.is_none()
        && selection_background.is_none()
    {
        return;
    }
    for child in &mut parent.children {
        if child.first_line.is_none() {
            child.first_line = first_line;
        }
        if child.first_letter.is_none() {
            child.first_letter = first_letter;
        }
        if child.selection_colour.is_none() {
            child.selection_colour = selection_colour;
        }
        if child.selection_background.is_none() {
            child.selection_background = selection_background;
        }
        Builder::inherit_pseudo(child);
    }
}

/// The `src` an image or an inline SVG box carries; empty for anything else.
    fn image_source(&self, id: NodeId) -> String {
        let node = self.doc.node(id);
        if node.tag() == Some("img") {
            node.attributes().get("src").map(|s| s.to_string()).unwrap_or_default()
        } else if node.tag() == Some("svg") {
            format!("__inline_svg_{}", id.0)
        } else {
            String::new()
        }
    }

    /// What the box paints: face, colour, fill, gradients, border, outline and
    /// shadows.
    fn apply_chrome(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let metrics = &ctx.metrics;
        layout.font_size = metrics.font_size;
        layout.font = metrics.font.clone();
        layout.color = metrics.color;
        layout.background = metrics.background;
        layout.filter = metrics.filter;
        layout.snap_axis = metrics.snap.axis;
        layout.snap_mandatory = metrics.snap.mandatory;
        layout.snap_align = metrics.snap.align;
        layout.backdrop = metrics.decor.backdrop;
        layout.float = metrics.decor.float;
        layout.grid_subgrid = metrics.decor.subgrid;
        layout.marker = metrics.decor.marker.clone();
        layout.first_line = metrics.decor.first_line;
        layout.first_letter = metrics.decor.first_letter;
        layout.selection_colour = metrics.decor.selection_colour;
        layout.selection_background = metrics.decor.selection_background;
        layout.backdrop_colour = metrics.decor.modal_backdrop;
        layout.background_gradients = metrics.background_gradients.clone();
        layout.border_colors = metrics.edges.border_colors;
        layout.border_styles = metrics.edges.border_styles;
        layout.outline_width = metrics.edges.outline.width;
        layout.outline_offset = metrics.edges.outline.offset;
        layout.outline_color = metrics.edges.outline.color;
        layout.outline_style = metrics.edges.outline.style;
        layout.shadows = resolve_shadows(&ctx.style, metrics.font_size, ctx.avail_width, metrics.color);
    }

    /// Margins, padding, border and the four size bounds.
    fn apply_box_model(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let metrics = &ctx.metrics;
        layout.margin = metrics.edges.margin;
        layout.padding = metrics.edges.padding;
        layout.border = metrics.edges.border;
        layout.margin_auto_left = metrics.edges.margin_auto_left;
        layout.margin_auto_right = metrics.edges.margin_auto_right;
        layout.min_width = metrics.sizing.min_width;
        layout.max_width = metrics.sizing.max_width;
        layout.min_height = metrics.sizing.min_height;
        layout.max_height = metrics.sizing.max_height;
    }

    /// flex-grow/shrink/basis and `align-self`, read when the box is a child of
    /// a flex container.
    fn apply_flex_item(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        layout.flex_grow = ctx.metrics.item.grow;
        layout.flex_shrink = ctx.metrics.item.shrink;
        layout.flex_basis = ctx.metrics.item.basis;
        layout.align_self = ctx.metrics.item.align_self;
    }

    /// Alignment, line height, decoration and the spacing this box's own text
    /// flow uses.
    fn apply_text_style(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        layout.text_align = ctx.metrics.text.align;
        layout.line_height = ctx.metrics.text.line_height;
        layout.text_decoration = ctx.metrics.text.decoration;
        layout.letter_spacing = ctx.metrics.text.flow.letter_spacing;
        layout.word_spacing = ctx.metrics.text.flow.word_spacing;
    }

    /// How many columns a grid container asks for, the named areas, the item's
    /// own area and the gaps between the tracks.
    fn apply_grid(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let areas = parse_grid_areas(ctx.style.get("grid-template-areas"));
        // A template can imply its column count with no `grid-template-columns`:
        // `"head head" "side main"` is two columns.
        let area_cols = area_columns(&areas);
        layout.grid_columns = ctx.metrics.grid.columns.max(area_cols).max(1);
        layout.grid_areas = areas;
        layout.grid_area = grid_area_name(Some(&ctx.style));
        layout.grid_span = ctx.metrics.grid.span;
        layout.grid_col_gap = ctx.metrics.grid.col_gap;
        layout.grid_row_gap = ctx.metrics.grid.row_gap;
    }

    /// Position mode, `z-index` and the four offsets (a percentage `top` stays a
    /// fraction until the containing block's height is known).
    fn apply_placement(&self, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let placement = &ctx.metrics.placement;
        layout.position = placement.position;
        layout.fixed = placement.fixed;
        layout.z_index = placement.z_index;
        layout.off_top = placement.top;
        layout.off_top_pct = placement.top_pct;
        layout.off_left = placement.left;
        layout.off_right = placement.right;
        layout.off_bottom = placement.bottom;
        layout.off_bottom_pct = placement.bottom_pct;
    }
}
