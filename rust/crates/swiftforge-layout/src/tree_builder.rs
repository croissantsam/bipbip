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
                    background_gradients: Vec::new(),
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
        let background_gradients = resolve_gradients(&style);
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
                background_gradients: Vec::new(),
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
            background_gradients,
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

