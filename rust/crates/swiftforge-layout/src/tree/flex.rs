use super::*;

impl<'a> Builder<'a> {
    /// A flex item's `order` (default 0).
    fn order_of(&self, id: NodeId) -> i64 {
        match self.style(id).and_then(|style| style.get("order")) {
            Some(Value::Number(n)) => *n as i64,
            Some(Value::Length(n, _)) => *n as i64,
            Some(Value::Ident(s)) | Some(Value::Raw(s)) => s.trim().parse().unwrap_or(0),
            _ => 0,
        }
    }

    /// Lay out a flex container (single line, row or column). Children are
    /// sized to their content (or explicit width/height) and positioned along
    /// the main axis; the container's main size is the sum of children.
    pub(crate) fn build_flex(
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

        // How a wrapping container shares the cross-axis space between its lines.
        // `stretch` is the default, but a container sized to its lines has no
        // space to stretch, so it packs like `flex-start`.
        let align_content = match ident_str("align-content").as_deref() {
            Some("center") => 1,
            Some("flex-end") | Some("end") => 2,
            Some("space-between") => 3,
            Some("space-around") => 4,
            Some("space-evenly") => 5,
            _ => 0,
        };

        // `row-gap`/`column-gap` are the gaps between rows and between columns;
        // a flex container puts one on its main axis and the other between its
        // lines, depending on its direction. Each longhand falls back to the
        // `gap` shorthand, which sets both.
        let gap_px = |name: &str| -> Option<f32> {
            style.get(name).map(|v| v.to_px(font_size, width))
        };
        let shorthand = gap_px("gap");
        let longhand = |name: &str| gap_px(name).or(shorthand).unwrap_or(0.0);
        let (gap, cross_gap) = if column {
            (longhand("row-gap"), longhand("column-gap"))
        } else {
            (longhand("column-gap"), longhand("row-gap"))
        };

        let node = self.doc.node(id);
        let source_ids: Vec<NodeId> = node.children().to_vec();
        // `order`: the items are laid out — and painted, since the display list
        // walks this tree — in ascending `order`. A stable sort keeps the source
        // order for items with the same value (the default, 0).
        let mut ordered: Vec<(i64, usize, NodeId)> = source_ids
            .iter()
            .enumerate()
            .map(|(index, &child)| (self.order_of(child), index, child))
            .collect();
        ordered.sort_by_key(|(order, index, _)| (*order, *index));
        let child_ids: Vec<NodeId> = ordered.into_iter().map(|(_, _, child)| child).collect();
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
            let mut child_box = self.build_box(child, child_w, 0.0, pct_basis, Measure::Line);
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
                        let mut b = self.build_box(*nid, w, 0.0, pct_basis, Measure::Line);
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
        layout.align_content = align_content;
        layout.gap = gap;
        layout.cross_gap = cross_gap;
        // Cross-axis size: a row container is as tall as its tallest item, a
        // column container as wide as its widest item. Without this every row
        // flex container had height 0, so its background never painted.
        let cross_of = |c: &LayoutBox| -> f32 {
            if column {
                c.rect.width + c.margin.horizontal() + c.padding.horizontal() + c.border.horizontal()
            } else {
                c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical()
            }
        };
        let mut cross_extent: f32 = children.iter().map(cross_of).fold(0.0f32, f32::max);
        // A wrapping row container is as tall as the lines it makes, not just as
        // its tallest item — this is the height a table cell (or any box sized
        // before positioning) sees, and the one its background paints.
        if !column && flex_wrap && width > 0.0 {
            let mut heights: Vec<f32> = Vec::new();
            let mut used = 0.0f32;
            let mut line_height = 0.0f32;
            for child in &children {
                let w = child.rect.width
                    + child.margin.horizontal()
                    + child.padding.horizontal()
                    + child.border.horizontal();
                let gap_here = if line_height > 0.0 { gap } else { 0.0 };
                if used + gap_here + w > width && line_height > 0.0 {
                    heights.push(line_height);
                    used = 0.0;
                    line_height = 0.0;
                }
                used += if line_height > 0.0 { gap } else { 0.0 } + w;
                line_height = line_height.max(cross_of(child));
            }
            if line_height > 0.0 {
                heights.push(line_height);
            }
            if heights.len() > 1 {
                cross_extent = heights.iter().sum::<f32>() + cross_gap * (heights.len() - 1) as f32;
            }
        }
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
        // A `box-sizing: border-box` container measures its authored size from the
        // border box, so its own edges come out of the width and height.
        let border_box = matches!(
            style.get("box-sizing"),
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                if s.trim() == "border-box"
        );
        let edges_x = layout.padding.horizontal() + layout.border.horizontal();
        let edges_y = layout.padding.vertical() + layout.border.vertical();
        let content_of = |value: f32, edges: f32| {
            if border_box {
                (value - edges).max(0.0)
            } else {
                value
            }
        };
        // Explicit width (e.g. width:100%) resolves against the available width.
        if let Some(w) = style.get("width").map(|v| v.to_px(font_size, width)).filter(|w| *w > 0.0) {
            layout.rect.width = content_of(w, edges_x);
        }
        // Explicit height overrides the content/cross height.
        if let Some(h) = style.get("height").map(|v| v.to_px(font_size, pct_basis)).filter(|h| *h > 0.0) {
            layout.rect.height = content_of(h, edges_y);
        }
        // `min-width`/`max-width` and `min-height`/`max-height` bound the result
        // (min wins when a floor and a ceiling cross).
        layout.rect.width = layout.rect.width.min(layout.max_width).max(layout.min_width);
        layout.rect.height = layout.rect.height.min(layout.max_height).max(layout.min_height);
        layout
    }
}
