//! Layout tree construction: DOM + computed styles -> layout boxes.

use std::collections::HashMap;

use swiftforge_css::{ComputedStyle, Value};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_text::{BuiltInShaper, Shaper};

use crate::layout_box::{BoxKind, LayoutBox, LineBox, Spacing};

/// Lay out `doc` with the given computed styles into a forest of layout boxes
/// (one root block for the document). `viewport_width` is the initial containing
/// block width.
pub fn layout_document(
    doc: &Document,
    styles: &HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
) -> LayoutBox {
    let shaper = BuiltInShaper::default();
    let mut builder = Builder {
        doc,
        styles,
        shaper: &shaper,
    };
    let root = doc.root();

    // The document root behaves as a block spanning the viewport.
    let mut root_box = builder.build_box(root, viewport_width, 0.0, viewport_width);
    root_box.kind = BoxKind::Block;
    root_box.rect.x = 0.0;
    root_box.rect.y = 0.0;
    if root_box.rect.width <= 0.0 {
        root_box.rect.width = viewport_width;
    }
    position_children(&mut root_box, 0.0, 0.0);
    root_box
}

/// Assign absolute coordinates to a box's children given the box's content
/// origin. Children stack vertically (block flow) with margins/padding/border.
fn position_children(plant: &mut LayoutBox, content_x: f32, content_y: f32) {
    if plant.kind == BoxKind::Grid {
        position_grid(plant, content_x, content_y);
        return;
    }
    if plant.kind == BoxKind::Flex {
        position_flex(plant, content_x, content_y);
        // handle absolute children inside flex
        for child in &mut plant.children {
            if child.position == 2 || child.position == 3 {
                let top = if !child.off_top.is_nan() { child.off_top }
                    else if !child.off_bottom.is_nan() { (plant.rect.height - child.off_bottom - child.rect.height).max(0.0) }
                    else { 0.0 };
                let left = if !child.off_left.is_nan() { child.off_left }
                    else if !child.off_right.is_nan() { (plant.rect.width - child.off_right - child.rect.width).max(0.0) }
                    else { 0.0 };
                child.rect.x = content_x + left;
                child.rect.y = content_y + top;
                let cx = child.rect.x;
                let cy = child.rect.y;
                position_children(child, cx, cy);
            }
        }
        return;
    }
    let mut y = content_y;
    for child in &mut plant.children {
        if child.position == 2 || child.position == 3 {
            // absolute/fixed: remove from flow
            let top = if !child.off_top.is_nan() { child.off_top }
                else if !child.off_bottom.is_nan() { (plant.rect.height - child.off_bottom - child.rect.height).max(0.0) }
                else { 0.0 };
            let left = if !child.off_left.is_nan() { child.off_left }
                else if !child.off_right.is_nan() { (plant.rect.width - child.off_right - child.rect.width).max(0.0) }
                else { 0.0 };
            child.rect.x = content_x + left;
            child.rect.y = content_y + top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy);
            continue;
        }
        let child_x = if child.margin_auto_left && child.margin_auto_right {
            let avail = plant.rect.width - (child.rect.width + child.padding.horizontal() + child.border.horizontal());
            content_x + (avail / 2.0).max(0.0) + child.padding.left + child.border.left
        } else if child.margin_auto_left {
            let avail = plant.rect.width - (child.rect.width + child.padding.horizontal() + child.border.horizontal() + child.margin.right);
            content_x + avail.max(0.0) + child.padding.left + child.border.left
        } else if child.margin_auto_right {
            content_x + child.margin.left + child.padding.left + child.border.left
        } else {
            content_x + child.margin.left + child.padding.left + child.border.left
        };
        child.rect.x = child_x;
        child.rect.y = y + child.margin.top + child.padding.top + child.border.top;
        let child_content_x = child.rect.x;
        let child_content_y = child.rect.y;
        position_children(child, child_content_x, child_content_y);
        // transform (translate/scale) applies to the rendered box.
        child.rect.x += child.tx;
        child.rect.y += child.ty;
        child.rect.width *= child.sx;
        child.rect.height *= child.sy;
        // relative offset
        if child.position == 1 || child.position == 4 {
            if !child.off_top.is_nan() { child.rect.y += child.off_top; }
            if !child.off_left.is_nan() { child.rect.x += child.off_left; }
        }
        y += child.margin.top
            + child.border.top
            + child.padding.top
            + child.rect.height
            + child.padding.bottom
            + child.border.bottom
            + child.margin.bottom;
    }
}

/// Position flex children along the main axis (row or column).
fn position_flex(plant: &mut LayoutBox, content_x: f32, content_y: f32) {
    let column = plant.flex_column;
    let _ = plant.flex_wrap;
    let gap = plant.gap;
    let jc = plant.justify_content;
    let ai = plant.align_items;
    let n = plant.children.len();
    if n == 0 {
        return;
    }

    // Column layout (no wrap for now).
    if column {
        let mut offset = 0.0;
        for (i, child) in plant.children.iter_mut().enumerate() {
            // Default align-items:stretch — a column flex item fills the cross
            // (width) axis (the pct_basis-derived explicit width already set on
            // the box is preserved by taking the max).
            if ai == 0 {
                let stretched = (plant.rect.width - child.margin.horizontal() - child.padding.horizontal() - child.border.horizontal()).max(0.0);
                if stretched > child.rect.width {
                    child.rect.width = stretched;
                }
            }
            let cross_free = (plant.rect.width - (child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal())).max(0.0);
            let cross_offset = match ai {
                1 => 0.0,
                2 => cross_free / 2.0,
                3 => cross_free,
                _ => 0.0,
            };
            child.rect.x = content_x + cross_offset + child.margin.left + child.padding.left + child.border.left;
            child.rect.y = content_y + offset + child.margin.top + child.padding.top + child.border.top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy);
            child.rect.x += child.tx;
            child.rect.y += child.ty;
            child.rect.width *= child.sx;
                child.rect.height *= child.sy;
            offset += child.margin.top + child.border.top + child.padding.top
                + child.rect.height + child.padding.bottom + child.border.bottom + child.margin.bottom;
            if i + 1 < n { offset += gap; }
        }
        return;
    }

    // Row layout with optional wrap. An intrinsic (width<=0) container has no
    // definite width: f32::MAX is only a stand-in for "never wrap". It must not
    // be treated as free space, or justify-content/flex-grow would compute
    // astronomical offsets that push boxes off-screen.
    let has_definite_width = plant.rect.width > 0.0;
    let container_width = if has_definite_width { plant.rect.width } else { f32::MAX };

    // flex-basis replaces the item's content-based main size before lines are
    // measured (`flex: 1` is basis 0, so the item starts empty and is grown).
    for child in plant.children.iter_mut() {
        if let Some(basis) = child.flex_basis {
            child.rect.width = basis.max(0.0);
        }
    }

    // Build lines of child indices.
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut current_width = 0.0;
    for i in 0..n {
        let child = &plant.children[i];
        let w = child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal();
        // Wrap onto a new line when the item would overflow the container.
        // (Even without `flex-wrap`, this keeps content on-screen instead of
        // overflowing horizontally; intrinsic containers use f32::MAX width
        // and therefore never wrap.)
        // Only wrap when the author asked for it (`flex-wrap: wrap`).
        if plant.flex_wrap && !current.is_empty() && current_width + gap + w > container_width {
            lines.push(current);
            current = Vec::new();
            current_width = 0.0;
        }
        if !current.is_empty() {
            current_width += gap;
        }
        current.push(i);
        current_width += w;
    }
    if !current.is_empty() {
        lines.push(current);
    }

    // Position each line.
    let mut y_offset = 0.0;
    let mut max_line_height: f32 = 0.0;
    for line in &lines {
        let line_count = line.len();
        // total main width of this line
        let mut line_main = 0.0;
        for (j, &idx) in line.iter().enumerate() {
            let child = &plant.children[idx];
            let w = child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal();
            line_main += w;
            if j + 1 < line_count {
                line_main += gap;
            }
        }
        // flex-shrink: when the line overflows, shrink items proportionally to
        // their flex-shrink factor so they fit the container (e.g. a width:100%
        // input sharing a row with buttons).
        if has_definite_width && line_main > container_width {
            // CSS weights shrink by `flex-shrink * base size`, so a wide item
            // gives up more space than a narrow one.
            let weight = |c: &LayoutBox| -> f32 {
                if c.flex_shrink > 0.0 { c.flex_shrink * c.rect.width.max(1.0) } else { 0.0 }
            };
            let total_shrink: f32 = line.iter().map(|&idx| weight(&plant.children[idx])).sum();
            if total_shrink > 0.0 {
                let overflow = line_main - container_width;
                for &idx in line {
                    let s = weight(&plant.children[idx]);
                    if s > 0.0 {
                        let w = plant.children[idx].rect.width - overflow * (s / total_shrink);
                        plant.children[idx].rect.width = w.max(0.0);
                    }
                }
                line_main = container_width;
            }
        }
        let free = if has_definite_width {
            (container_width - line_main).max(0.0)
        } else {
            0.0
        };
        // flex-basis overrides the main size, then flex-grow shares positive free
        // space proportionally.
        let mut grew = false;
        if !column {
            let total_grow: f32 = line.iter().map(|&idx| plant.children[idx].flex_grow).sum();
            if free > 0.0 && total_grow > 0.0 {
                for &idx in line {
                    let g = plant.children[idx].flex_grow;
                    if g > 0.0 {
                        plant.children[idx].rect.width += free * (g / total_grow);
                    }
                }
                grew = true;
            }
        }
        // Auto margins on flex items absorb free space (e.g. `margin-left:auto`
        // pushes an item to the right). They take precedence over justify-content.
        let has_auto = line.iter().any(|&idx| {
            let c = &plant.children[idx];
            c.margin_auto_left || c.margin_auto_right
        });
        let free = if grew { 0.0 } else { free };
        let mut remaining_free = if has_auto { free } else { 0.0 };
        let (mut offset, extra_gap) = if has_auto || grew {
            (0.0, 0.0)
        } else { match jc {
            1 => (free / 2.0, 0.0),
            2 => (free, 0.0),
            3 => {
                if line_count > 1 { (0.0, free / (line_count as f32 - 1.0)) } else { (0.0, 0.0) }
            }
            4 => {
                let g = free / line_count as f32;
                (g / 2.0, g)
            }
            5 => {
                let g = free / (line_count as f32 + 1.0);
                (g, g)
            }
            _ => (0.0, 0.0),
        } };

        // line height
        let mut line_height: f32 = 0.0;
        for &idx in line {
            let child = &plant.children[idx];
            let h = child.rect.height + child.margin.vertical() + child.padding.vertical() + child.border.vertical();
            if h > line_height { line_height = h; }
        }

        for (j, &idx) in line.iter().enumerate() {
            let child = &mut plant.children[idx];
            if child.margin_auto_left {
                offset += remaining_free;
                remaining_free = 0.0;
            }
            let cross_free = (line_height - (child.rect.height + child.margin.vertical() + child.padding.vertical() + child.border.vertical())).max(0.0);
            let cross_offset = match ai {
                1 => 0.0,
                2 => cross_free / 2.0,
                3 => cross_free,
                _ => 0.0,
            };
            child.rect.x = content_x + offset + child.margin.left + child.padding.left + child.border.left;
            child.rect.y = content_y + y_offset + cross_offset + child.margin.top + child.padding.top + child.border.top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy);
            let w = child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal();
            offset += w;
            if child.margin_auto_right {
                offset += remaining_free;
                remaining_free = 0.0;
            }
            if j + 1 < line_count {
                offset += gap + extra_gap;
            }
        }
        y_offset += line_height + gap;
        if line_height > max_line_height { max_line_height = line_height; }
    }
    // update container height for wrapped content
    if lines.len() > 1 {
        plant.rect.height = y_offset;
    }
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a HashMap<NodeId, ComputedStyle>,
    shaper: &'a dyn Shaper,
}

impl<'a> Builder<'a> {
    fn style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&id)
    }

    /// Build a layout box for `id` with the given available content width.
    /// Returns the box with its content rect positioned at (0,0) relative to
    /// its own top-left; the parent positions it.
    fn build_box(&mut self, id: NodeId, avail_width: f32, _y: f32, pct_basis: f32) -> LayoutBox {
        // Inline style="display:none" hides the element (and its subtree).
        let inline_hidden = self.doc.node(id).attributes().get("style")
            .map(|s| { let s = s.replace(' ', ""); s.contains("display:none") })
            .unwrap_or(false);
        // Hide non-visual elements so their (raw) text content is not rendered.
        if let Some(tag) = self.doc.node(id).tag() {
            if inline_hidden || matches!(tag, "script" | "style" | "noscript" | "head" | "meta" | "link" | "title" | "template") {
                let node = id;
                return LayoutBox {
                    node,
                    kind: BoxKind::Block,
                    rect: crate::geometry::Rect::new(0.0, 0.0, 0.0, 0.0),
                    margin: Spacing::all(0.0),
                    padding: Spacing::all(0.0),
                    border: Spacing::all(0.0),
                    font_size: 0.0,
                    color: (0, 0, 0),
                    background: None,
                    border_radius: 0.0,
                    border_color: None,
                    flex_column: false,
                    flex_wrap: false,
                    justify_content: 0,
                    align_items: 0,
                    gap: 0.0,
                    flex_grow: 0.0,
                    flex_shrink: 1.0,
                    flex_basis: None,
                    text_align: 0,
                    line_height: 0.0,
                    margin_auto_left: false,
                    margin_auto_right: false,
                    text_decoration: false,
                    grid_columns: 1,
                    grid_span: 1,
                    grid_tracks: Vec::new(),
                    grid_col_gap: 0.0,
                    grid_row_gap: 0.0,
                    image_src: String::new(),
                    position: 0,
                    off_top: f32::NAN,
                    off_left: f32::NAN,
                    off_right: f32::NAN,
                    off_bottom: f32::NAN,
                    text: String::new(),
                    lines: Vec::new(),
                    children: Vec::new(),
                    hidden: false,
                    tx: 0.0,
                    ty: 0.0,
                    sx: 1.0,
                    sy: 1.0,
                    opacity: 1.0,
                };
            }
        }
        let style = self.style(id).cloned().unwrap_or_default();
        let display = style.display().to_string();
        let font_size = style
            .get("font-size")
            .map(|v| v.to_px(16.0, avail_width))
            .unwrap_or(16.0);
        let color = style
            .get("color")
            .and_then(|v| v.to_rgb())
            .unwrap_or((0, 0, 0));
        let mut background = resolve_background(&style);
        // Default chrome for form controls so they are visible without author CSS.
        if background.is_none() {
            match self.doc.node(id).tag() {
                Some("input") | Some("textarea") | Some("select") => background = Some((0xF1, 0xF3, 0xF4, 1.0)),
                Some("button") => background = Some((0xE8, 0xEA, 0xED, 1.0)),
                _ => {}
            }
        }
        let border_radius = style.get("border-radius").map(|v| v.to_px(font_size, avail_width)).unwrap_or(0.0);

        let margin = self.spacing(&style, "margin", avail_width);
        // Detect `auto` margins (longhand or shorthand) so flex/block layout can
        // absorb free space with them.
        let is_auto = |v: Option<&swiftforge_css::Value>| matches!(v, Some(swiftforge_css::Value::Ident(s)) if s == "auto");
        let margin_auto_left = is_auto(style.get("margin-left")) || is_auto(style.get("margin"));
        let margin_auto_right = is_auto(style.get("margin-right")) || is_auto(style.get("margin"));
        // flex item properties (used when this box is a child of a flex container).
        let css_num = |v: Option<&swiftforge_css::Value>| -> Option<f32> {
            match v {
                Some(swiftforge_css::Value::Number(n)) => Some(*n),
                Some(swiftforge_css::Value::Length(n, _)) => Some(*n),
                Some(swiftforge_css::Value::Raw(s)) => s.trim().parse::<f32>().ok(),
                _ => None,
            }
        };
        let flex_grow = css_num(style.get("flex-grow")).unwrap_or(0.0);
        let flex_shrink = css_num(style.get("flex-shrink")).unwrap_or(1.0);
        // `None` = auto (content size); `Some(0.0)` is a real basis from
        // `flex: 1`, which must replace the content size before flexing.
        let flex_basis = style.get("flex-basis").map(|v| v.to_px(font_size, avail_width));
        let padding = self.spacing(&style, "padding", avail_width);
        // Borders need per-side width/style/color resolution: `border` is a
        // shorthand (`1px solid #ccc`), not a spacing value.
        let resolved_border = resolve_border(&style, font_size, avail_width, color);
        let border = resolved_border.0;

        // Resolve position offsets.
        let position = match style.get("position") {
            Some(swiftforge_css::Value::Ident(s)) if s == "relative" => 1,
            Some(swiftforge_css::Value::Ident(s)) if s == "absolute" => 2,
            Some(swiftforge_css::Value::Ident(s)) if s == "fixed" => 3,
            Some(swiftforge_css::Value::Ident(s)) if s == "sticky" => 4,
            _ => 0,
        };
        // outer not yet defined; use avail_width
        let off_top = style.get("top").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);
        let off_left = style.get("left").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);
        let off_right = style.get("right").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);
        let off_bottom = style.get("bottom").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);

        let text_align = match style.get("text-align") {
            Some(swiftforge_css::Value::Ident(s)) if s == "center" => 1,
            Some(swiftforge_css::Value::Ident(s)) if s == "right" || s == "end" => 2,
            _ => 0,
        };

        let line_height = style.get("line-height").map(|v| v.to_px(font_size, avail_width)).unwrap_or(0.0);


        let margin_auto_left = style.get("margin-left").map(|v| matches!(v, swiftforge_css::Value::Ident(s) if s == "auto")).unwrap_or(false);
        let margin_auto_right = style.get("margin-right").map(|v| matches!(v, swiftforge_css::Value::Ident(s) if s == "auto")).unwrap_or(false);
        let text_decoration = style.get("text-decoration").map(|v| match v {
            swiftforge_css::Value::Ident(s) => s.contains("underline"),
            _ => false,
        }).unwrap_or(false);

        let grid_columns = parse_grid_columns(style.get("grid-template-columns"));
        let grid_col_gap = style.get("column-gap")
            .or_else(|| style.get("gap"))
            .map(|v| v.to_px(font_size, avail_width))
            .unwrap_or(0.0);
        let grid_row_gap = style.get("row-gap")
            .or_else(|| style.get("gap"))
            .map(|v| v.to_px(font_size, avail_width))
            .unwrap_or(0.0);

        // Resolve content width.
        let outer = avail_width;
        let used_by_edges = margin.horizontal() + padding.horizontal() + border.horizontal();
        let content_width = (outer - used_by_edges).max(0.0);
        let width = style
            .get("width")
            .map(|v| v.to_px(font_size, outer))
            .filter(|w| *w > 0.0)
            .unwrap_or(content_width);

        // display:none removes the box from layout entirely.
        if display == "none" {
            return LayoutBox {
                node: id,
                kind: BoxKind::Block,
                rect: crate::geometry::Rect::new(0.0, 0.0, 0.0, 0.0),
                margin: Spacing::all(0.0),
                padding: Spacing::all(0.0),
                border: Spacing::all(0.0),
                font_size,
                color,
                background: None,
                border_radius: 0.0,
                border_color: None,
                flex_column: false,
                flex_wrap: false,
                justify_content: 0,
                align_items: 0,
                gap: 0.0,
                flex_grow: 0.0,
                flex_shrink: 1.0,
                flex_basis: None,
                text_align: 0,
                line_height: 0.0,
                margin_auto_left: false,
                margin_auto_right: false,
                text_decoration: false,
                grid_columns: 1,
                grid_span: 1,
                grid_tracks: Vec::new(),
                grid_col_gap: 0.0,
                grid_row_gap: 0.0,
                image_src: String::new(),
                position: 0,
                off_top: f32::NAN,
                off_left: f32::NAN,
                off_right: f32::NAN,
                off_bottom: f32::NAN,
                text: String::new(),
                lines: Vec::new(),
                children: Vec::new(),
                hidden: false,
                tx: 0.0,
                ty: 0.0,
                sx: 1.0,
                sy: 1.0,
                opacity: 1.0,
            };
        }

        let kind = if display == "grid" || display == "inline-grid" {
            BoxKind::Grid
        } else if display == "block" || display == "inline-block" {
            BoxKind::Block
        } else {
            BoxKind::Inline
        };

        let mut node = self.doc.node(id);
        let is_text = node.kind() == NodeKind::Text;
        let image_src = if node.tag() == Some("img") {
            node.attributes().get("src").map(|s| s.to_string()).unwrap_or_default()
        } else if node.tag() == Some("svg") {
            format!("__inline_svg_{}", id.0)
        } else {
            String::new()
        };


        let mut layout = LayoutBox {
            node: id,
            kind,
            rect: crate::geometry::Rect::new(0.0, 0.0, width, 0.0),
            margin,
            padding,
            border,
            font_size,
            color,
            background,
            border_radius,
            border_color: resolved_border.1,
            flex_column: false,
            flex_wrap: false,
            justify_content: 0,
            align_items: 0,
            gap: 0.0,
            flex_grow,
            flex_shrink,
            flex_basis,
            text_align,
            line_height,
            margin_auto_left,
            margin_auto_right,
            text_decoration,
            grid_columns,
            grid_span: parse_grid_span(style.get("grid-column")),
            grid_tracks: Vec::new(),
            grid_col_gap,
            grid_row_gap,
            image_src,
            position,
            off_top,
            off_left,
            off_right,
            off_bottom,
            text: String::new(),
            lines: Vec::new(),
            children: Vec::new(),
            hidden: false,
            tx: 0.0,
            ty: 0.0,
            sx: 1.0,
            sy: 1.0,
            opacity: 1.0,
        };

        // A grid item is laid out against the tracks it occupies, not the
        // container width (e.g. a `lg:col-span-2` hero panel).
        let grid_sizes: Vec<f32> = if display == "grid" && width > 0.0 {
            resolved_track_sizes(
                &parse_grid_tracks(style.get("grid-template-columns"), font_size, pct_basis),
                grid_columns,
                width,
                grid_col_gap,
            )
        } else {
            Vec::new()
        };

        if is_text {
            layout.kind = BoxKind::Text;
            let text = node.text().unwrap_or("").to_string();
            layout.text = text.clone();
            // width <= 0 means "intrinsic" (e.g. a flex item): measure without
            // wrapping and shrink to the widest line.
            let measure_w = if width <= 0.0 { f32::MAX } else { width };
            layout.lines = self.line_break(&text, font_size, measure_w);
            layout.rect.height = self.text_height(&layout.lines, font_size);
            if width <= 0.0 {
                layout.rect.width = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
            }
            return layout;
        }
        let is_image = node.tag() == Some("img") || node.tag() == Some("svg");
        if is_image {
            layout.kind = BoxKind::Image;
            let attr_w = node.attributes().get("width").and_then(|w| w.parse::<f32>().ok());
            let attr_h = node.attributes().get("height").and_then(|h| h.parse::<f32>().ok());
            // Fall back to a sane default when neither an attribute nor a
            // positive containing width is available (e.g. a flex item with an
            // intrinsic width of 0), otherwise the icon collapses to 0x0.
            layout.rect.width = attr_w
                .filter(|w| *w > 0.0)
                .or(Some(layout.rect.width).filter(|w| *w > 0.0))
                .unwrap_or(16.0);
            layout.rect.height = attr_h
                .filter(|h| *h > 0.0)
                .or(Some(layout.rect.height).filter(|h| *h > 0.0))
                .unwrap_or(16.0);
            layout.children.clear();
        }

        // Flex container: lay out children in a row/column.
        if display == "flex" || display == "inline-flex" {
            return self.build_flex(id, &style, width, font_size, &layout, pct_basis);
        }

        // Element: recurse into children, building block/inline children.
        let child_ids: Vec<NodeId> = node.children().to_vec();
        let mut cursor_y = 0.0;
        // Consecutive inline fragments (text nodes, spans, links) form one text
        // stream so they wrap together instead of each becoming its own line.
        let mut inline_buf = String::new();
        // Column cursor for grid auto-placement (track widths per child).
        let mut grid_col = 0usize;
        for child in child_ids {
            if self.doc.node(child).kind() == NodeKind::Comment {
                continue;
            }
            let child_display = self
                .style(child)
                .map(|s| s.display().to_string())
                .unwrap_or_else(|| "inline".to_string());
            // Text and simple inline elements (spans, links, emphasis) belong
            // to this box's text flow: fold them in so the paragraph wraps as
            // one stream. Anything else stacks as its own block box.
            let child_kind = self.doc.node(child).kind();
            // Children of flex/grid containers are independent boxes even when
            // their tag is inline, and positioned children are out of flow.
            let parent_is_container =
                matches!(display.as_str(), "flex" | "inline-flex" | "grid" | "inline-grid");
            let child_positioned = matches!(
                self.style(child).and_then(|s| s.get("position")),
                Some(swiftforge_css::Value::Ident(p))
                    if matches!(p.as_str(), "absolute" | "fixed" | "relative" | "sticky")
            );
            let inline_foldable = child_kind == NodeKind::Text
                || (!parent_is_container
                    && !child_positioned
                    && child_kind == NodeKind::Element
                    && child_display == "inline"
                    && self
                        .doc
                        .node(child)
                        .tag()
                        .map(is_inline_text_tag)
                        .unwrap_or(false)
                    && !self.is_hidden_style(child)
                    && self.inline_only(child));
            if !inline_foldable {
                self.flush_inline_text(
                    &mut layout, &mut inline_buf, font_size, width, color, text_align, &mut cursor_y,
                );
                let mut child_avail = width;
                if !grid_sizes.is_empty() {
                    let cols = grid_sizes.len();
                    let span = parse_grid_span(self.style(child).and_then(|s| s.get("grid-column")))
                        .clamp(1, cols as u32) as usize;
                    let start = grid_col.min(cols - 1);
                    let take = span.min(cols - start);
                    child_avail = grid_sizes[start..start + take].iter().sum::<f32>()
                        + grid_col_gap * (take.saturating_sub(1)) as f32;
                    grid_col = (start + take) % cols;
                }
                let child_box = self.build_box(child, child_avail, cursor_y, pct_basis);
                // Absolutely/fixed-positioned children are out of flow and must
                // not contribute to the parent's content height.
                if child_box.position != 2 && child_box.position != 3 {
                    let child_outer_h = child_box.rect.height
                        + child_box.padding.vertical()
                        + child_box.border.vertical()
                        + child_box.margin.vertical();
                    cursor_y += child_outer_h;
                }
                layout.children.push(child_box);
            } else {
                // Inline/text child: append to the current text stream.
                self.collect_inline(child, &mut inline_buf);
            }
        }
        self.flush_inline_text(
            &mut layout, &mut inline_buf, font_size, width, color, text_align, &mut cursor_y,
        );

        // Generate ::before / ::after content as text children.
        for (key, is_before) in [("__before:content", true), ("__after:content", false)] {
            if let Some(v) = style.get(key) {
                let raw = match v { swiftforge_css::Value::Ident(s) => s.clone(), swiftforge_css::Value::Raw(s) => s.clone(), _ => String::new() };
                let t = raw.trim().trim_matches('"').to_string();
                if !t.is_empty() && t != "none" {
                    let lines = self.line_break(&t, font_size, if width <= 0.0 { f32::MAX } else { width });
                    let h = self.text_height(&lines, font_size);
                    let w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
                    let tb = make_text_box(t, lines, w, h, font_size, color);
                    if is_before { layout.children.insert(0, tb); } else { layout.children.push(tb); }
                }
            }
        }

        // Intrinsic (max-content) width for flex/grid items built with width<=0.
        // Image boxes have no children to measure; their size was already set
        // from width/height attributes (or the fallback) above.
        if width <= 0.0 && !is_image {
            let child_w = layout.children.iter()
                .filter(|c| c.position != 2 && c.position != 3)
                .map(|c| c.rect.width + c.padding.horizontal() + c.border.horizontal() + c.margin.horizontal())
                .fold(0.0f32, f32::max);
            let text_w = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
            layout.rect.width = child_w.max(text_w);
        }

        // Explicit height overrides content height.
        let content_h = style
            .get("height")
            .map(|v| v.to_px(font_size, 0.0))
            .filter(|h| *h > 0.0)
            .unwrap_or(if is_image { layout.rect.height } else { cursor_y });
        layout.rect.height = content_h;
        // Explicit width overrides content/intrinsic width (e.g. width:100%).
        // Percentages resolve against the available width, not the viewport: in
        // an intrinsic (width-0) container `width:100%` is indefinite, not 1280px.
        let explicit_w = style.get("width").map(|v| v.to_px(font_size, outer)).filter(|w| *w > 0.0);
        if let Some(w) = explicit_w {
            layout.rect.width = w;
        }
        // max-width caps the used width (e.g. a centered search box).
        if let Some(mw) = style.get("max-width").map(|v| v.to_px(font_size, outer)).filter(|w| *w > 0.0) {
            if layout.rect.width > mw {
                layout.rect.width = mw;
            }
        }
        // visibility:hidden — skip painting this box (children may override).
        layout.hidden = inline_hidden || matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden");
        // `clip-path: inset(50%)` (Tailwind's `.sr-only`) clips the box to zero
        // area: none of its text is visible even though the box still exists.
        if let Some(swiftforge_css::Value::Raw(s)) | Some(swiftforge_css::Value::Ident(s)) = style.get("clip-path") {
            if s.replace(' ', "").contains("inset(50%)") {
                layout.hidden = true;
            }
        }
        // Text is laid out in child text boxes, so hiding this box alone would
        // still let them paint: hide the whole subtree.
        if layout.hidden {
            hide_subtree(&mut layout);
        }
        // Resolve grid-template-columns into track sizes (px; negative = fr units, 0 = auto).
        layout.grid_tracks = parse_grid_tracks(style.get("grid-template-columns"), font_size, pct_basis);
        let (tx, ty, tsx, tsy) = parse_transform(style.get("transform"), font_size, pct_basis);
        layout.tx = tx; layout.ty = ty; layout.sx = tsx; layout.sy = tsy;
        layout.opacity = match style.get("opacity") { Some(swiftforge_css::Value::Number(n)) => *n, _ => 1.0 };
        // Form controls with no text content still need a visible box.
        if layout.rect.height <= 0.0 {
            if matches!(node.tag(), Some("input") | Some("button") | Some("textarea") | Some("select")) {
                layout.rect.height = font_size * 1.6;
            }
        }
        // Render a visible input/textarea's placeholder as muted text inside
        // the box. Hidden inputs (type=hidden, aria-hidden, display:none) are
        // skipped so their decoy values are not shown.
        let is_hidden = node.attributes().get("type").map(|t| t.eq_ignore_ascii_case("hidden")).unwrap_or(false)
            || node.attributes().get("aria-hidden").map(|v| v == "true").unwrap_or(false)
            || node.attributes().get("style").map(|s| s.replace(' ', "").contains("display:none")).unwrap_or(false);
        if (node.tag() == Some("input") || node.tag() == Some("textarea")) && !is_hidden {
            let ph = node
                .attributes()
                .get("placeholder")
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| node.attributes().get("aria-label").map(|s| s.to_string()));
            if let Some(t) = ph {
                if !t.is_empty() {
                    let avail = (layout.rect.width - 12.0).max(10.0);
                    layout.lines = self.line_break(&t, font_size, avail);
                    layout.text = t;
                    layout.color = (0x80, 0x80, 0x80);
                    let lh = font_size * 1.2;
                    let off = ((layout.rect.height - lh) / 2.0).max(0.0);
                    for l in layout.lines.iter_mut() {
                        l.y += off;
                    }
                }
            }
        }
        let _ = node;
        layout
    }

    /// Lay out a flex container (single line, row or column). Children are
    /// sized to their content (or explicit width/height) and positioned along
    /// the main axis; the container's main size is the sum of children.
    fn build_flex(
        &mut self,
        id: NodeId,
        style: &swiftforge_css::ComputedStyle,
        width: f32,
        font_size: f32,
        base: &LayoutBox,
        pct_basis: f32,
    ) -> LayoutBox {
        let ident_str = |name: &str| -> Option<String> {
            match style.get(name) {
                Some(swiftforge_css::Value::Ident(s)) => Some(s.trim().to_string()),
                Some(swiftforge_css::Value::Raw(s)) => Some(s.trim().to_string()),
                _ => None,
            }
        };
        let column = match ident_str("flex-direction").as_deref() {
            Some("column") | Some("column-reverse") => true,
            _ => false,
        };
        let flex_wrap = match ident_str("flex-wrap").as_deref() {
            Some("wrap") | Some("wrap-reverse") => true,
            _ => false,
        };

        let justify_content = match ident_str("justify-content").as_deref() {
            Some("center") => 1,
            Some("flex-end") | Some("end") => 2,
            Some("space-between") => 3,
            Some("space-around") => 4,
            Some("space-evenly") => 5,
            _ => 0,
        };

        let align_items = match ident_str("align-items").as_deref() {
            Some("flex-start") | Some("start") => 1,
            Some("center") => 2,
            Some("flex-end") | Some("end") => 3,
            _ => 0,
        };

        let gap = style
            .get("gap")
            .map(|v| v.to_px(font_size, width))
            .unwrap_or(0.0);

        let node = self.doc.node(id);
        let child_ids: Vec<NodeId> = node.children().to_vec();
        let mut children = Vec::new();
        // Each built child with its flex-grow factor (0 = fixed size).
        let mut child_nodes: Vec<(NodeId, f32)> = Vec::new();
        for child in child_ids {
            if self.doc.node(child).kind() == NodeKind::Comment {
                continue;
            }
            let grow = self
                .style(child)
                .and_then(|s| s.get("flex-grow"))
                .map(|v| match v {
                    Value::Number(n) => *n,
                    Value::Length(n, _) => *n,
                    _ => 0.0,
                })
                .unwrap_or(0.0);
            // Row items are measured at their intrinsic size first; column items
            // stretch to the container's cross size (width).
            let child_w = if column { width } else { 0.0 };
            let mut child_box = self.build_box(child, child_w, 0.0, pct_basis);
            // Flex items are blockified: their display becomes block-level
            // (inline/inline-block -> block). This is required for nested
            // flex/grid layouts to size and position correctly.
            if child_box.kind == BoxKind::Inline {
                child_box.kind = BoxKind::Block;
            }
            children.push(child_box);
            child_nodes.push((child, grow));
        }

        // Second pass: size growing row items from the space left after fixed
        // items, then re-build them so their contents wrap at the right width.
        if !column && width > 0.0 {
            let total_grow: f32 = child_nodes.iter().map(|(_, g)| *g).sum();
            if total_grow > 0.0 {
                let gap_total = gap * children.len().saturating_sub(1) as f32;
                let fixed: f32 = children
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| child_nodes[*i].1 <= 0.0)
                    .map(|(_, c)| {
                        c.rect.width + c.margin.horizontal() + c.padding.horizontal() + c.border.horizontal()
                    })
                    .sum();
                let avail = (width - fixed - gap_total).max(0.0);
                for (i, (nid, g)) in child_nodes.iter().enumerate() {
                    if *g > 0.0 {
                        let w = avail * *g / total_grow;
                        let mut b = self.build_box(*nid, w, 0.0, pct_basis);
                        if b.kind == BoxKind::Inline {
                            b.kind = BoxKind::Block;
                        }
                        children[i] = b;
                    }
                }
            }
        }

        // Measure main-axis extent, including the gaps between items: an
        // intrinsic (shrink-to-fit) flex container must be wide enough for its
        // items *and* their gaps, or it lays out a line wider than itself and
        // wraps content that fits.
        let gap_total = if children.len() > 1 {
            gap * (children.len() - 1) as f32
        } else {
            0.0
        };
        let main_extent: f32 = children
            .iter()
            .map(|c| {
                if column {
                    c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical()
                } else {
                    c.rect.width + c.margin.horizontal() + c.padding.horizontal() + c.border.horizontal()
                }
            })
            .sum::<f32>()
            + gap_total;

        let mut layout = base.clone();
        layout.kind = BoxKind::Flex;
        layout.flex_column = column;
        layout.flex_wrap = flex_wrap;
        layout.justify_content = justify_content;
        layout.align_items = align_items;
        layout.gap = gap;
        // Cross-axis size: a row container is as tall as its tallest item, a
        // column container as wide as its widest item. Without this every row
        // flex container had height 0, so its background never painted.
        let cross_extent: f32 = children
            .iter()
            .map(|c| {
                if column {
                    c.rect.width + c.margin.horizontal() + c.padding.horizontal() + c.border.horizontal()
                } else {
                    c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical()
                }
            })
            .fold(0.0f32, f32::max);
        layout.children = children;
        if column {
            layout.rect.height = main_extent;
            if layout.rect.width <= 0.0 {
                layout.rect.width = cross_extent;
            }
        } else {
            if width > 0.0 {
                layout.rect.width = width;
            } else {
                layout.rect.width = main_extent;
            }
            layout.rect.height = cross_extent;
        }
        // Explicit width (e.g. width:100%) resolves against the available width.
        if let Some(w) = style.get("width").map(|v| v.to_px(font_size, width)).filter(|w| *w > 0.0) {
            layout.rect.width = w;
        }
        // Explicit height overrides the content/cross height.
        if let Some(h) = style.get("height").map(|v| v.to_px(font_size, pct_basis)).filter(|h| *h > 0.0) {
            layout.rect.height = h;
        }
        layout
    }

    /// Lay out the accumulated inline text as one wrapped text box and advance
    /// the flow cursor past it.
    #[allow(clippy::too_many_arguments)]
    fn flush_inline_text(
        &self,
        layout: &mut LayoutBox,
        buf: &mut String,
        font_size: f32,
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
        let lines = self.line_break(&text, font_size, measure_w);
        let h = self.text_height(&lines, font_size);
        let max_w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        // Full content width keeps `text-align` centring relative to the box.
        let box_w = if width > 0.0 { width } else { max_w };
        let mut tb = make_text_box(text, lines, box_w, h, font_size, color);
        tb.text_align = text_align;
        layout.children.push(tb);
        *cursor_y += h;
    }

    /// True when a subtree is only text and simple inline elements, so it can
    /// be folded into the parent's text flow without losing any layout.
    fn inline_only(&self, id: NodeId) -> bool {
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
    fn is_hidden_style(&self, id: NodeId) -> bool {
        let Some(style) = self.style(id) else { return false };
        if style.display() == "none" {
            return true;
        }
        if matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden") {
            return true;
        }
        matches!(style.get("clip-path"), Some(swiftforge_css::Value::Raw(s)) | Some(swiftforge_css::Value::Ident(s)) if s.replace(' ', "").contains("inset(50%)"))
    }

    fn collect_inline(&self, id: NodeId, out: &mut String) {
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

    fn line_break(&self, text: &str, font_size: f32, width: f32) -> Vec<LineBox> {
        if text.is_empty() {
            return vec![LineBox { y: 0.0, width: 0.0, start: 0, end: 0 }];
        }
        let mut lines = Vec::new();
        let mut current_width = 0.0;
        let mut y = 0.0;
        let line_height = font_size * 1.2;
        // Byte range covered by the line being assembled.
        let mut line_start = 0usize;
        let mut line_end = 0usize;
        let mut has_word = false;

        // Wrap on whitespace boundaries.
        for (word, word_start) in split_keep_space(text) {
            let word_end = word_start + word.len();
            let shaped = self.shaper.shape(word, font_size);
            if has_word && current_width + shaped.width > width {
                lines.push(LineBox {
                    y,
                    width: current_width,
                    start: line_start,
                    end: line_end,
                });
                y += line_height;
                current_width = 0.0;
                has_word = false;
                // Trim a leading space on the new line.
                if word.starts_with(|c: char| c.is_whitespace()) {
                    continue;
                }
            }
            if !has_word {
                line_start = word_start;
                has_word = true;
            }
            current_width += shaped.width;
            line_end = word_end;
        }
        lines.push(LineBox {
            y,
            width: current_width,
            start: line_start,
            end: line_end,
        });
        lines
    }

    fn text_height(&self, lines: &[LineBox], font_size: f32) -> f32 {
        lines.len() as f32 * font_size * 1.2
    }

    fn spacing(&self, style: &ComputedStyle, name: &str, container: f32) -> Spacing {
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

/// Resolve per-side border widths and color from longhands, the
/// `border-width`/`border-style`/`border-color` shorthands and the `border`
/// shorthand itself. A side only exists when its style is not `none`.
/// Resolve a box's background paint. Real gradients are not painted yet, so a
/// gradient contributes its first color stop (with its alpha) instead of
/// dropping the background entirely — glass/frosted panels are gradients.
fn resolve_background(style: &ComputedStyle) -> Option<(u8, u8, u8, f32)> {
    if let Some(c) = style.get("background-color").and_then(|v| v.to_rgba()) {
        return Some(c);
    }
    for prop in ["background", "background-image"] {
        let Some(v) = style.get(prop) else { continue };
        if let Some(text) = css_text(v) {
            if text.contains("gradient(") {
                if let Some(c) = gradient_first_stop(&text) {
                    return Some(c);
                }
                continue;
            }
        }
        if let Some(c) = v.to_rgba() {
            return Some(c);
        }
    }
    None
}

/// The first real color stop of a `linear-gradient(...)`/`radial-gradient(...)`.
fn gradient_first_stop(text: &str) -> Option<(u8, u8, u8, f32)> {
    let open = text.find("gradient(")? + "gradient(".len();
    let mut depth = 1usize;
    let mut end = text.len();
    for (i, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = open + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &text[open..end];
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (i, ch) in body.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    for part in parts {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        // A stop may be `#fff 40%` or `oklab(...) 0%`: take the color token,
        // which ends at its closing parenthesis when it is a color function.
        let color_text = if p.contains('(') && !p.starts_with('#') {
            let mut d = 0usize;
            let mut e = p.len();
            for (i, ch) in p.char_indices() {
                match ch {
                    '(' => d += 1,
                    ')' => {
                        d -= 1;
                        if d == 0 {
                            e = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            &p[..e]
        } else {
            p.split_whitespace().next().unwrap_or(p)
        };
        if let Some(c) = swiftforge_css::parse_value(color_text).and_then(|v| v.to_rgba()) {
            return Some(c);
        }
    }
    None
}

fn resolve_border(
    style: &ComputedStyle,
    font_size: f32,
    container: f32,
    current_color: (u8, u8, u8),
) -> (Spacing, Option<(u8, u8, u8, f32)>) {
    let shorthand = style.get("border").and_then(css_text);
    let mut widths = Spacing::default();
    let mut color: Option<(u8, u8, u8, f32)> = None;

    for (idx, side) in ["top", "right", "bottom", "left"].into_iter().enumerate() {
        let side_style = style
            .get(&format!("border-{side}-style"))
            .and_then(css_text)
            .or_else(|| {
                style.get("border-style").map(|v| match css_text(v) {
                    Some(s) => pick_shorthand(&s, idx),
                    None => String::new(),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(shorthand_style))
            .unwrap_or_default();
        let side_style = side_style.trim().to_ascii_lowercase();
        if !is_border_style(&side_style) || side_style == "none" || side_style == "hidden" {
            continue;
        }

        let side_width = style
            .get(&format!("border-{side}-width"))
            .map(|v| v.to_px(font_size, container))
            .or_else(|| {
                style.get("border-width").map(|v| match css_text(v) {
                    Some(s) => length_token_px(&pick_shorthand(&s, idx), font_size, container)
                        .unwrap_or(0.0),
                    None => v.to_px(font_size, container),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(|s| shorthand_width(s, font_size, container)))
            .unwrap_or(0.0);
        if side_width <= 0.0 {
            continue;
        }
        match side {
            "top" => widths.top = side_width,
            "right" => widths.right = side_width,
            "bottom" => widths.bottom = side_width,
            _ => widths.left = side_width,
        }

        let side_color = style
            .get(&format!("border-{side}-color"))
            .and_then(|v| v.to_rgba())
            .or_else(|| {
                style.get("border-color").and_then(|v| match css_text(v) {
                    Some(s) => swiftforge_css::Value::Raw(pick_shorthand(&s, idx)).to_rgba(),
                    None => v.to_rgba(),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(shorthand_color).map(|c| (c.0, c.1, c.2, 1.0)))
            .unwrap_or((current_color.0, current_color.1, current_color.2, 1.0));
        color = Some(side_color);
    }
    (widths, color)
}

/// Parse a bare length token (`2px`, `0.125rem`, `50%`) to pixels.
fn length_token_px(token: &str, font_size: f32, container: f32) -> Option<f32> {
    let t = token.trim();
    let (number, unit) = if let Some(n) = t.strip_suffix("px") {
        (n, "px")
    } else if let Some(n) = t.strip_suffix("rem") {
        (n, "rem")
    } else if let Some(n) = t.strip_suffix("em") {
        (n, "em")
    } else if let Some(n) = t.strip_suffix('%') {
        (n, "%")
    } else {
        (t, "")
    };
    let value: f32 = number.trim().parse().ok()?;
    Some(match unit {
        "px" => value,
        "rem" => value * 16.0,
        "em" => value * font_size,
        "%" => value / 100.0 * container,
        _ => value,
    })
}

fn css_text(v: &swiftforge_css::Value) -> Option<String> {
    match v {
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => Some(s.trim().to_string()),
        _ => None,
    }
}

fn is_border_style(t: &str) -> bool {
    matches!(
        t,
        "none" | "hidden" | "dotted" | "dashed" | "solid" | "double" | "groove" | "ridge" | "inset" | "outset"
    )
}

/// Pick the value for side `idx` out of a 1–4 value CSS shorthand.
fn pick_shorthand(s: &str, idx: usize) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    // A single functional value (`rgb(...)`, `oklch(...)`, `color-mix(...)`) is
    // one value even though it contains spaces.
    if let Some(open) = s.find('(') {
        if s.ends_with(')') && !s[..open].contains(' ') {
            return s.to_string();
        }
    }
    let parts: Vec<&str> = s.split_whitespace().collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        2 => if idx % 2 == 0 { parts[0] } else { parts[1] }.to_string(),
        3 => match idx {
            0 => parts[0],
            2 => parts[2],
            _ => parts[1],
        }
        .to_string(),
        _ => parts[idx.min(3)].to_string(),
    }
}

/// Width token inside a `border` shorthand (`1px solid #ccc`).
fn shorthand_width(s: &str, font_size: f32, container: f32) -> Option<f32> {
    for tok in s.split_whitespace() {
        match tok {
            "thin" => return Some(1.0),
            "medium" => return Some(3.0),
            "thick" => return Some(5.0),
            "0" => return Some(0.0),
            _ => {}
        }
        if is_border_style(tok) || tok.starts_with('#') || tok.contains('(') {
            continue;
        }
        if let Some(px) = length_token_px(tok, font_size, container) {
            return Some(px);
        }
    }
    None
}

/// Style keyword inside a `border` shorthand.
fn shorthand_style(s: &str) -> Option<String> {
    s.split_whitespace()
        .find(|t| is_border_style(t))
        .map(|t| t.to_string())
}

/// Color token inside a `border` shorthand.
fn shorthand_color(s: &str) -> Option<(u8, u8, u8)> {
    if let Some(open) = s.find('(') {
        if let Some(close) = s.rfind(')') {
            let name_start = s[..open]
                .rfind(|c: char| c.is_whitespace())
                .map(|i| i + 1)
                .unwrap_or(0);
            if let Some(c) = swiftforge_css::Value::Raw(s[name_start..=close].to_string()).to_rgb() {
                return Some(c);
            }
        }
    }
    for tok in s.split_whitespace() {
        if is_border_style(tok) || tok == "0" {
            continue;
        }
        if let Some(c) = swiftforge_css::Value::Raw(tok.to_string()).to_rgb() {
            return Some(c);
        }
    }
    None
}

/// Mark a box and everything below it as not painted.
fn hide_subtree(b: &mut LayoutBox) {
    b.hidden = true;
    for child in &mut b.children {
        hide_subtree(child);
    }
}

/// Tags that participate in a text flow (as opposed to laying out their own
/// box), so a parent can fold them into its own wrapped text stream.
fn is_inline_text_tag(tag: &str) -> bool {
    matches!(
        tag,
        "span" | "a" | "em" | "strong" | "b" | "i" | "small" | "code" | "mark" | "u"
            | "s" | "sub" | "sup" | "cite" | "abbr" | "q" | "time" | "del" | "ins" | "kbd"
            | "samp" | "var" | "label" | "legend" | "figcaption"
    )
}

/// Split text into words, keeping trailing spaces attached to the word.
fn split_keep_space(text: &str) -> Vec<(&str, usize)> {
    // Group each word with the whitespace that follows it, keeping the byte
    // offset of every group so lines can carry exact text ranges.
    let mut marks: Vec<(usize, bool)> = text
        .char_indices()
        .map(|(i, c)| (i, c.is_whitespace()))
        .collect();
    marks.push((text.len(), false));
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < marks.len() {
        let start = marks[i].0;
        if marks[i].1 {
            while i + 1 < marks.len() && marks[i].1 {
                i += 1;
            }
        } else {
            while i + 1 < marks.len() && !marks[i].1 {
                i += 1;
            }
            while i + 1 < marks.len() && marks[i].1 {
                i += 1;
            }
        }
        out.push((&text[start..marks[i].0], start));
    }
    out
}

/// Parse a transform string into (tx, ty, sx, sy). Supports translate/translateX/Y/scale.
fn parse_transform(value: Option<&swiftforge_css::Value>, font_size: f32, basis: f32) -> (f32, f32, f32, f32) {
    let s = match value {
        Some(swiftforge_css::Value::Ident(s)) => s.clone(),
        Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        _ => return (0.0, 0.0, 1.0, 1.0),
    };
    let s = s.trim();
    if s.is_empty() || s == "none" { return (0.0, 0.0, 1.0, 1.0); }
    let (mut tx, mut ty, mut sx, mut sy) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            let mut name = String::from(c);
            while let Some(&n) = chars.peek() {
                if n.is_ascii_alphabetic() { name.push(n); chars.next(); } else { break; }
            }
            // skip to '('
            while let Some(&n) = chars.peek() { if n=='(' { chars.next(); break; } else { chars.next(); } }
            let mut args = String::new();
            let mut depth = 1;
            while let Some(n) = chars.next() {
                if n=='(' { depth+=1; }
                if n==')' { depth-=1; if depth==0 { break; } }
                args.push(n);
            }
            let nums: Vec<f32> = args.split(',').map(|t| {
                let t = t.trim();
                let t = t.strip_suffix("px").or_else(|| t.strip_suffix("deg")).unwrap_or(t);
                t.parse().unwrap_or(0.0)
            }).collect();
            match name.as_str() {
                "translate" => { tx += nums.first().copied().unwrap_or(0.0); ty += nums.get(1).copied().unwrap_or(0.0); }
                "translateX" => { tx += nums.first().copied().unwrap_or(0.0); }
                "translateY" => { ty += nums.first().copied().unwrap_or(0.0); }
                "scale" => { let v=nums.first().copied().unwrap_or(1.0); sx*=v; sy*=nums.get(1).copied().unwrap_or(v); }
                "scaleX" => { sx*=nums.first().copied().unwrap_or(1.0); }
                "scaleY" => { sy*=nums.first().copied().unwrap_or(1.0); }
                _ => {}
            }
        }
    }
    let _ = (font_size, basis);
    (tx, ty, sx, sy)
}

/// Build a text LayoutBox (for generated ::before/::after content).
fn make_text_box(text: String, lines: Vec<LineBox>, w: f32, h: f32, font_size: f32, color: (u8,u8,u8)) -> LayoutBox {
    LayoutBox {
        node: NodeId(0),
        kind: BoxKind::Text,
        rect: crate::geometry::Rect::new(0.0, 0.0, w, h),
        margin: Spacing::all(0.0),
        padding: Spacing::all(0.0),
        border: Spacing::all(0.0),
        font_size,
        color,
        background: None,
        border_radius: 0.0,
        border_color: None,
        flex_column: false,
        flex_wrap: false,
        justify_content: 0,
        align_items: 0,
        gap: 0.0,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: None,
        text_align: 0,
        line_height: 0.0,
        margin_auto_left: false,
        margin_auto_right: false,
        text_decoration: false,
        grid_columns: 1,
        grid_span: 1,
        grid_tracks: Vec::new(),
        grid_col_gap: 0.0,
        grid_row_gap: 0.0,
        image_src: String::new(),
        position: 0,
        off_top: f32::NAN,
        off_left: f32::NAN,
        off_right: f32::NAN,
        off_bottom: f32::NAN,
        text,
        lines,
        children: Vec::new(),
        hidden: false,
        tx: 0.0,
        ty: 0.0,
        sx: 1.0,
        sy: 1.0,
        opacity: 1.0,
    }
}

/// Parse `grid-template-columns` into track sizes. Positive = px, negative = -fr, 0 = auto.
fn parse_grid_tracks(value: Option<&swiftforge_css::Value>, font_size: f32, basis: f32) -> Vec<f32> {
    let s = match value {
        Some(swiftforge_css::Value::Ident(s)) => s.clone(),
        Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        _ => return Vec::new(),
    };
    let s = s.trim();
    if s.is_empty() { return Vec::new(); }
    // expand repeat(N, ...)
    let mut tokens: Vec<String> = Vec::new();
    if s.starts_with("repeat(") && s.ends_with(')') {
        let inner = &s[7..s.len()-1];
        if let Some(comma) = inner.find(',') {
            let n: usize = inner[..comma].trim().parse().unwrap_or(1);
            let rest = inner[comma+1..].trim();
            for _ in 0..n { tokens.push(rest.to_string()); }
        }
    } else {
        for t in s.split_whitespace() { tokens.push(t.to_string()); }
    }
    let mut out = Vec::new();
    for t in tokens {
        if let Some(fr) = t.strip_suffix("fr") {
            let v: f32 = fr.trim().parse().unwrap_or(1.0);
            out.push(-v); // negative = fr
        } else if let Some(px) = t.strip_suffix("px") {
            out.push(px.trim().parse().unwrap_or(0.0));
        } else if let Some(pc) = t.strip_suffix('%') {
            out.push(pc.trim().parse::<f32>().unwrap_or(0.0) / 100.0 * basis);
        } else if t == "auto" {
            out.push(0.0);
        } else {
            out.push(t.parse().unwrap_or(0.0));
        }
    }
    out
}

/// Parse `grid-template-columns` into a column count (basic subset).
fn parse_grid_columns(value: Option<&swiftforge_css::Value>) -> u32 {
    let Some(v) = value else { return 1; };
    let s = match v {
        swiftforge_css::Value::Ident(s) => s.clone(),
        swiftforge_css::Value::Raw(s) => s.clone(),
        swiftforge_css::Value::Length(_, _) => return 1,
        _ => return 1,
    };
    let s = s.trim();
    if s.is_empty() { return 1; }
    // repeat(N, ...) 
    if s.starts_with("repeat(") && s.ends_with(')') {
        let inner = &s[7..s.len() - 1];
        if let Some(comma) = inner.find(',') {
            let n: u32 = inner[..comma].trim().parse().unwrap_or(1);
            return n.max(1);
        }
    }
    // count space-separated tracks (ignoring function groups)
    let mut count = 0u32;
    let mut depth: u32 = 0;
    let mut in_track = false;
    for ch in s.chars() {
        match ch {
            '(' => { depth += 1; in_track = true; }
            ')' => { depth = depth.saturating_sub(1); if depth == 0 { in_track = false; count += 1; } }
            c if c.is_whitespace() && depth == 0 => {
                if in_track { count += 1; in_track = false; }
            }
            _ => { if !in_track { in_track = true; } }
        }
    }
    if in_track { count += 1; }
    count.max(1)
}

/// Position grid children into resolved column tracks (auto-placement row-major).
fn position_grid(plant: &mut LayoutBox, content_x: f32, content_y: f32) {
    let cols = if !plant.grid_tracks.is_empty() { plant.grid_tracks.len() } else { plant.grid_columns.max(1) as usize };
    let cols = cols.max(1);
    let gap = plant.grid_col_gap;
    let container_w = plant.rect.width.max(0.0);
    // Resolve track sizes: negative = fr, 0 = auto.
    let mut sizes: Vec<f32> = if !plant.grid_tracks.is_empty() { plant.grid_tracks.clone() } else { vec![0.0; cols] };
    let fixed: f32 = sizes.iter().filter(|&&s| s > 0.0).sum();
    let fr_total: f32 = sizes.iter().filter(|&&s| s < 0.0).map(|s| -s).sum();
    let free = (container_w - fixed - gap * (cols as f32 - 1.0)).max(0.0);
    let auto_share = if fr_total > 0.0 { 0.0 } else { free / cols as f32 };
    for s in sizes.iter_mut() {
        if *s < 0.0 {
            *s = if fr_total > 0.0 { free * (-*s) / fr_total } else { 0.0 };
        } else if *s == 0.0 {
            *s = auto_share;
        }
    }
    let n = plant.children.len();
    if n == 0 { return; }
    // Auto-place items row-major, advancing by the columns each item spans.
    let mut placements: Vec<(usize, usize, usize)> = Vec::with_capacity(n);
    let mut row = 0usize;
    let mut col = 0usize;
    for (i, child) in plant.children.iter().enumerate() {
        let span = (child.grid_span as usize).clamp(1, cols);
        if col + span > cols {
            row += 1;
            col = 0;
        }
        placements.push((i, row, col));
        col += span;
        if col >= cols {
            col = 0;
            row += 1;
        }
    }
    let rows = placements.iter().map(|&(_, r, _)| r).max().unwrap_or(0) + 1;
    // Row heights (a spanning item contributes to the row it starts in).
    let mut row_heights = vec![0.0f32; rows];
    for &(i, r, _) in &placements {
        let c = &plant.children[i];
        let h = c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical();
        if h > row_heights[r] { row_heights[r] = h; }
    }
    let row_gap = if plant.grid_row_gap > 0.0 { plant.grid_row_gap } else { gap };
    let mut row_y = Vec::with_capacity(rows);
    let mut acc = 0.0;
    for h in &row_heights { row_y.push(acc); acc += h + row_gap; }
    // x offsets per column
    let mut col_x = Vec::with_capacity(cols);
    let mut xacc = 0.0;
    for s in &sizes { col_x.push(xacc); xacc += s + gap; }
    for &(i, r, c) in &placements {
        let child = &mut plant.children[i];
        let span = (child.grid_span as usize).clamp(1, cols - c);
        let track_w: f32 = sizes[c..c + span].iter().sum::<f32>() + gap * (span - 1) as f32;
        child.rect.width = (track_w - child.margin.horizontal() - child.padding.horizontal() - child.border.horizontal()).max(0.0);
        child.rect.x = content_x + col_x[c] + child.margin.left + child.padding.left + child.border.left;
        child.rect.y = content_y + row_y[r] + child.margin.top + child.padding.top + child.border.top;
        let cx = child.rect.x;
        let cy = child.rect.y;
        position_children(child, cx, cy);
    }
    let total_height = row_y.last().copied().unwrap_or(0.0) + row_heights.last().copied().unwrap_or(0.0);
    plant.rect.height = total_height.max(plant.rect.height);
}

/// Resolve column track sizes (negative = fr, 0 = auto) against the container.
fn resolved_track_sizes(tracks: &[f32], columns: u32, container_w: f32, gap: f32) -> Vec<f32> {
    let cols = if !tracks.is_empty() { tracks.len() } else { columns.max(1) as usize }.max(1);
    let mut sizes: Vec<f32> = if !tracks.is_empty() { tracks.to_vec() } else { vec![0.0; cols] };
    let fixed: f32 = sizes.iter().filter(|&&s| s > 0.0).sum();
    let fr_total: f32 = sizes.iter().filter(|&&s| s < 0.0).map(|s| -s).sum();
    let free = (container_w - fixed - gap * (cols as f32 - 1.0)).max(0.0);
    let auto_share = if fr_total > 0.0 { 0.0 } else { free / cols as f32 };
    for s in sizes.iter_mut() {
        if *s < 0.0 {
            *s = if fr_total > 0.0 { free * (-*s) / fr_total } else { 0.0 };
        } else if *s == 0.0 {
            *s = auto_share;
        }
    }
    sizes
}

/// Parse `grid-column` into the number of tracks the item spans.
fn parse_grid_span(value: Option<&swiftforge_css::Value>) -> u32 {
    let s = match value {
        Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        Some(swiftforge_css::Value::Number(n)) => return (*n).max(1.0) as u32,
        _ => return 1,
    };
    let s = s.replace(' ', "");
    if let Some(rest) = s.strip_prefix("span") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().unwrap_or(1).max(1);
    }
    if let Some((a, b)) = s.split_once('/') {
        let a: u32 = a.parse().unwrap_or(1);
        let b: u32 = b.parse().unwrap_or(1);
        return b.saturating_sub(a).max(1);
    }
    1
}
