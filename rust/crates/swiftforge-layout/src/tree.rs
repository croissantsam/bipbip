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

    // Row layout with optional wrap.
    let container_width = if plant.rect.width > 0.0 { plant.rect.width } else { f32::MAX };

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
        if !current.is_empty() && current_width + gap + w > container_width {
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
        if line_main > container_width {
            let total_shrink: f32 = line.iter().map(|&idx| plant.children[idx].flex_shrink).sum();
            if total_shrink > 0.0 {
                let overflow = line_main - container_width;
                for &idx in line {
                    let s = plant.children[idx].flex_shrink;
                    if s > 0.0 {
                        let reduce = overflow * (s / total_shrink);
                        let w = plant.children[idx].rect.width - reduce;
                        plant.children[idx].rect.width = w.max(0.0);
                    }
                }
                line_main = container_width;
            }
        }
        let free = (container_width - line_main).max(0.0);
        // flex-basis overrides the main size, then flex-grow shares positive free
        // space proportionally.
        let mut grew = false;
        if !column {
            for &idx in line {
                let b = plant.children[idx].flex_basis;
                if b > 0.0 {
                    plant.children[idx].rect.width = b;
                }
            }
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
                    flex_column: false,
                    flex_wrap: false,
                    justify_content: 0,
                    align_items: 0,
                    gap: 0.0,
                    flex_grow: 0.0,
                    flex_shrink: 1.0,
                    flex_basis: 0.0,
                    text_align: 0,
                    line_height: 0.0,
                    margin_auto_left: false,
                    margin_auto_right: false,
                    text_decoration: false,
                    grid_columns: 1,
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
        let mut background = style.get("background-color").and_then(|v| v.to_rgb())
            .or_else(|| style.get("background").and_then(|v| v.to_rgb()));
        // Default chrome for form controls so they are visible without author CSS.
        if background.is_none() {
            match self.doc.node(id).tag() {
                Some("input") | Some("textarea") | Some("select") => background = Some((0xF1, 0xF3, 0xF4)),
                Some("button") => background = Some((0xE8, 0xEA, 0xED)),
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
        let flex_basis = style.get("flex-basis").map(|v| v.to_px(font_size, avail_width)).unwrap_or(0.0);
        let padding = self.spacing(&style, "padding", avail_width);
        let border = self.spacing(&style, "border", avail_width);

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
                flex_column: false,
                flex_wrap: false,
                justify_content: 0,
                align_items: 0,
                gap: 0.0,
                flex_grow: 0.0,
                flex_shrink: 1.0,
                flex_basis: 0.0,
                text_align: 0,
                line_height: 0.0,
                margin_auto_left: false,
                margin_auto_right: false,
                text_decoration: false,
                grid_columns: 1,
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
        if node.tag() == Some("img") || node.tag() == Some("svg") {
            layout.kind = BoxKind::Image;
            let attr_w = node.attributes().get("width").and_then(|w| w.parse::<f32>().ok());
            let attr_h = node.attributes().get("height").and_then(|h| h.parse::<f32>().ok());
            layout.rect.width = attr_w.or(Some(layout.rect.width)).unwrap_or(16.0);
            layout.rect.height = attr_h.or(Some(layout.rect.height)).unwrap_or(16.0);
            layout.children.clear();
        }

        // Flex container: lay out children in a row/column.
        if display == "flex" || display == "inline-flex" {
            return self.build_flex(id, &style, width, font_size, &layout, pct_basis);
        }

        // Element: recurse into children, building block/inline children.
        let child_ids: Vec<NodeId> = node.children().to_vec();
        let mut cursor_y = 0.0;
        for child in child_ids {
            if self.doc.node(child).kind() == NodeKind::Comment {
                continue;
            }
            let child_display = self
                .style(child)
                .map(|s| s.display().to_string())
                .unwrap_or_else(|| "inline".to_string());
            // M1: treat all children as block for stacking simplicity,
            // except text which becomes a line in the parent.
            if child_display == "block" || self.doc.node(child).kind() == NodeKind::Element {
                let child_box = self.build_box(child, width, cursor_y, pct_basis);
                let child_outer_h = child_box.rect.height
                    + child_box.padding.vertical()
                    + child_box.border.vertical()
                    + child_box.margin.vertical();
                cursor_y += child_outer_h;
                layout.children.push(child_box);
            } else {
                // Inline/text child: fold into this box as a text line.
                let text = self.inline_text(child);
                if !text.is_empty() {
                    let lw = if width <= 0.0 { f32::MAX } else { width };
                    let lines = self.line_break(&text, font_size, lw);
                    let h = self.text_height(&lines, font_size);
                    layout.text.push_str(&text);
                    layout.lines.extend(lines);
                    cursor_y += h;
                }
            }
        }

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
        if width <= 0.0 {
            let child_w = layout.children.iter()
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
            .unwrap_or(cursor_y);
        layout.rect.height = content_h;
        // Explicit width overrides content/intrinsic width (e.g. width:100%).
        let explicit_w = style.get("width").map(|v| v.to_px(font_size, pct_basis)).filter(|w| *w > 0.0);
        if let Some(w) = explicit_w {
            layout.rect.width = w;
        }
        // max-width caps the used width (e.g. a centered search box).
        if let Some(mw) = style.get("max-width").map(|v| v.to_px(font_size, pct_basis)).filter(|w| *w > 0.0) {
            if layout.rect.width > mw {
                layout.rect.width = mw;
            }
        }
        // visibility:hidden — skip painting this box (children may override).
        layout.hidden = inline_hidden || matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden");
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

        let node = self.doc.node(id);
        let child_ids: Vec<NodeId> = node.children().to_vec();
        let mut children = Vec::new();
        for child in child_ids {
            if self.doc.node(child).kind() == NodeKind::Comment {
                continue;
            }
            // Row flex items are content-sized (intrinsic main axis); column
            // flex items stretch to the container's cross size (width).
            let child_w = if column { width } else { 0.0 };
            let mut child_box = self.build_box(child, child_w, 0.0, pct_basis);
            // Flex items are blockified: their display becomes block-level
            // (inline/inline-block -> block). This is required for nested
            // flex/grid layouts to size and position correctly.
            if child_box.kind == BoxKind::Inline {
                child_box.kind = BoxKind::Block;
            }
            children.push(child_box);
        }

        // Measure main-axis extent.
        let main_extent: f32 = children
            .iter()
            .map(|c| {
                if column {
                    c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical()
                } else {
                    c.rect.width + c.margin.horizontal() + c.padding.horizontal() + c.border.horizontal()
                }
            })
            .sum();

        let gap = style
            .get("gap")
            .map(|v| v.to_px(font_size, width))
            .unwrap_or(0.0);
        let mut layout = base.clone();
        layout.kind = BoxKind::Flex;
        layout.flex_column = column;
        layout.flex_wrap = flex_wrap;
        layout.justify_content = justify_content;
        layout.align_items = align_items;
        layout.gap = gap;
        layout.children = children;
        if column {
            layout.rect.height = main_extent;
        } else {
            if width > 0.0 {
                layout.rect.width = width;
            } else {
                layout.rect.width = main_extent;
            }
        }
        // Explicit width (e.g. width:100%) resolves against the container basis.
        if let Some(w) = style.get("width").map(|v| v.to_px(font_size, pct_basis)).filter(|w| *w > 0.0) {
            layout.rect.width = w;
        }
        layout
    }

    /// Gather inline text from a subtree (text + inline elements).
    fn inline_text(&self, id: NodeId) -> String {
        let mut s = String::new();
        self.collect_inline(id, &mut s);
        s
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
            return vec![LineBox { y: 0.0, width: 0.0 }];
        }
        let mut lines = Vec::new();
        let mut line_start = 0.0; // not strictly needed; we track widths
        let mut current_width = 0.0;
        let mut y = 0.0;
        let line_height = font_size * 1.2;

        // Wrap on whitespace boundaries.
        for word in split_keep_space(text) {
            let shaped = self.shaper.shape(&word, font_size);
            if current_width > 0.0 && current_width + shaped.width > width {
                lines.push(LineBox {
                    y,
                    width: current_width,
                });
                y += line_height;
                current_width = 0.0;
                // Trim a leading space on the new line.
                if word.starts_with(' ') {
                    continue;
                }
            }
            current_width += shaped.width;
        }
        lines.push(LineBox {
            y,
            width: current_width,
        });
        let _ = line_start;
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

/// Split text into words, keeping trailing spaces attached to the word.
fn split_keep_space(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_space = false;
    for ch in text.chars() {
        let is_space = ch.is_whitespace();
        if is_space && !in_space {
            // starting a space run
            in_space = true;
            cur.push(ch);
        } else if !is_space {
            if in_space {
                // previous run was spaces attached to prior word; keep going
                in_space = false;
            }
            cur.push(ch);
        } else {
            cur.push(ch);
        }
        // Break after a word that is followed by space, or at end.
        if !in_space && cur.ends_with(|c: char| !c.is_whitespace()) {
            // peek handled below
        }
        // Simpler: break when we transition from non-space to space.
        let _ = ch;
    }
    // Fallback robust split: group non-space runs with following spaces.
    out.clear();
    let mut word = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            word.push(chars[i]);
            i += 1;
        } else {
            while i < chars.len() && !chars[i].is_whitespace() {
                word.push(chars[i]);
                i += 1;
            }
            // attach following spaces
            while i < chars.len() && chars[i].is_whitespace() {
                word.push(chars[i]);
                i += 1;
            }
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    if out.is_empty() {
        out.push(String::new());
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
        flex_column: false,
        flex_wrap: false,
        justify_content: 0,
        align_items: 0,
        gap: 0.0,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: 0.0,
        text_align: 0,
        line_height: 0.0,
        margin_auto_left: false,
        margin_auto_right: false,
        text_decoration: false,
        grid_columns: 1,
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
    let rows = (n + cols - 1) / cols;
    // row heights
    let mut row_heights = vec![0.0f32; rows];
    for i in 0..n {
        let r = i / cols;
        let c = &plant.children[i];
        let h = c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical();
        if h > row_heights[r] { row_heights[r] = h; }
    }
    // y offsets
    let mut row_y = Vec::with_capacity(rows);
    let mut acc = 0.0;
    for h in &row_heights { row_y.push(acc); acc += h + gap; }
    // x offsets per column
    let mut col_x = Vec::with_capacity(cols);
    let mut xacc = 0.0;
    for s in &sizes { col_x.push(xacc); xacc += s + gap; }
    for i in 0..n {
        let r = i / cols;
        let c = i % cols;
        let child = &mut plant.children[i];
        // size the item to its grid track (content-box).
        child.rect.width = (sizes[c] - child.margin.horizontal() - child.padding.horizontal() - child.border.horizontal()).max(0.0);
        child.rect.x = content_x + col_x[c] + child.margin.left + child.padding.left + child.border.left;
        child.rect.y = content_y + row_y[r] + child.margin.top + child.padding.top + child.border.top;
        let cx = child.rect.x;
        let cy = child.rect.y;
        position_children(child, cx, cy);
    }
    let total_height = row_y.last().copied().unwrap_or(0.0) + row_heights.last().copied().unwrap_or(0.0);
    plant.rect.height = total_height.max(plant.rect.height);
}
