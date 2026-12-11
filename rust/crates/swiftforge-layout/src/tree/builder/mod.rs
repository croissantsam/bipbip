use super::columns;
use super::*;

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
        _y: f32,
        pct_basis: f32,
        measure: Measure,
    ) -> LayoutBox {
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
                    font: swiftforge_text::FontSpec::default(),
                    runs: Vec::new(),
                    color: (0, 0, 0),
                    background: None,
                    background_gradients: Vec::new(),
                    border_radius: 0.0,
                    border_colors: [None; 4],
                    border_styles: [0; 4],
                    outline_width: 0.0,
                    outline_offset: 0.0,
                    outline_color: None,
                    outline_style: 0,
                    shadows: Vec::new(),
                    flex_column: false,
                    flex_wrap: false,
                    justify_content: 0,
                    align_items: 0,
                    align_content: 0,
                    align_self: None,
                    min_height: 0.0,
                    min_width: 0.0,
                    max_width: f32::INFINITY,
                    max_height: f32::INFINITY,
                    gap: 0.0,
                    cross_gap: 0.0,
                    flex_grow: 0.0,
                    flex_shrink: 1.0,
                    flex_basis: None,
                    text_align: 0,
                    line_height: 0.0,
                    margin_auto_left: false,
                    margin_auto_right: false,
                    text_decoration: false,
                    letter_spacing: 0.0,
                    word_spacing: 0.0,
                    grid_columns: 1,
                    grid_span: 1,
                    grid_tracks: Vec::new(),
                    grid_col_gap: 0.0,
                    grid_row_gap: 0.0,
                    image_src: String::new(),
                    frame_src: String::new(),
                    position: 0,
                    z_index: None,
                    stacking_context: false,
                    fixed: false,
                    text_overflow: 0,
                    off_top: f32::NAN,
                    off_top_pct: f32::NAN,
                    off_left: f32::NAN,
                    off_right: f32::NAN,
                    off_bottom: f32::NAN,
                    off_bottom_pct: f32::NAN,
                    text: String::new(),
                    lines: Vec::new(),
                    children: Vec::new(),
                    hidden: false,
                    overflow: 0,
                    columns: 0,
                    column_gap: 0.0,
                    tx: 0.0,
                    tx_pct: 0.0,
                    ty_pct: 0.0,
                    ty: 0.0,
                    sx: 1.0,
                    sy: 1.0,
                    rotate: 0.0,
                    rotate_origin: (Origin::Fraction(0.5), Origin::Fraction(0.5)),
                    opacity: 1.0,
                };
            }
        }
        // Logical properties are resolved here, once, before any size or offset
        // is read: `inline-size` becomes `width` (`height` in a vertical mode)
        // and the rest of layout only sees physical names.
        let style = logical::with_physical_aliases(self.style(id).cloned().unwrap_or_default());
        let display = style.display().to_string();
        // An intrinsic keyword is not a length, so it takes two passes: measure
        // the content at an intrinsic width, then lay the box out at the width
        // that measurement chose. `intrinsic_done` marks the node being rebuilt,
        // so the measuring pass cannot recurse into itself.
        if measure == Measure::Line && avail_width > 0.0 && !self.intrinsic_done.contains(&id) {
            if let Some(kind) = intrinsic_width(&style) {
                // No width available in the measuring pass, so the run is not
                // broken at all unless the mode says to break at every word.
                let probe = self.build_box(id, 0.0, _y, pct_basis, kind.measure());
                let edges = probe.margin.horizontal()
                    + probe.padding.horizontal()
                    + probe.border.horizontal();
                let used = match kind {
                    IntrinsicWidth::Min | IntrinsicWidth::Max => probe.rect.width,
                    // `fit-content` is `max-content` clamped to the line: a box
                    // never exceeds the space its containing block offers.
                    IntrinsicWidth::Fit => probe.rect.width.min((avail_width - edges).max(0.0)),
                };
                self.intrinsic_done.insert(id);
                let box_ = self.build_box(id, used + edges, _y, pct_basis, Measure::Line);
                self.intrinsic_done.remove(&id);
                return box_;
            }
        }
        let font_size = style
            .get("font-size")
            .map(|v| v.to_px(16.0, avail_width))
            .unwrap_or(16.0);
        let font = resolve_font(&style);
        let color = style
            .get("color")
            .and_then(|v| v.to_rgb())
            .unwrap_or((0, 0, 0));
        let mut background = resolve_background(&style);
        let background_gradients = resolve_gradients(&style);
        // Default chrome for form controls so they are visible without author CSS.
        // An authored `background-color: transparent` (resolved to no fill) is a
        // real choice, not a missing one: a transparent button on a dark card
        // must show the card, not the browser's grey chrome.
        let author_background = ["background", "background-color", "background-image"]
            .iter()
            .any(|name| style.get(name).is_some());
        if background.is_none() && !author_background {
            match self.doc.node(id).tag() {
                Some("input") | Some("textarea") | Some("select") => background = Some((0xF1, 0xF3, 0xF4, 1.0)),
                Some("button") => background = Some((0xE8, 0xEA, 0xED, 1.0)),
                _ => {}
            }
        }
        let border_radius = style.get("border-radius").map(|v| v.to_px(font_size, avail_width)).unwrap_or(0.0);

        let margin = self.spacing(&style, "margin", font_size, avail_width);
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
        // `min-width`/`max-width` bound the used width, like the height bounds below.
        let min_width = style
            .get("min-width")
            .map(|v| v.to_px(font_size, avail_width))
            .unwrap_or(0.0)
            .max(0.0);
        let max_width = style
            .get("max-width")
            .filter(|v| !matches!(v, swiftforge_css::Value::Ident(s) if s.trim() == "none"))
            .map(|v| v.to_px(font_size, avail_width))
            .filter(|w| *w > 0.0)
            .unwrap_or(f32::INFINITY);
        // `min-height`/`max-height` bound the used height whatever its source:
        // an authored height, the content's height, or a stretch.
        let min_height = style
            .get("min-height")
            .map(|v| v.to_px(font_size, 0.0))
            .unwrap_or(0.0)
            .max(0.0);
        let max_height = style
            .get("max-height")
            .filter(|v| !matches!(v, swiftforge_css::Value::Ident(s) if s.trim() == "none"))
            .map(|v| v.to_px(font_size, 0.0))
            .filter(|h| *h > 0.0)
            .unwrap_or(f32::INFINITY);
        // `align-self` overrides the container's `align-items` for this item; any
        // other value (including `auto`) leaves the container's choice in place.
        // Both `Ident` and `Raw` are accepted: a value substituted through a custom
        // property comes back as `Raw`, and dropping it would silently ignore the
        // item's alignment.
        let align_self = match style.get("align-self") {
            Some(swiftforge_css::Value::Ident(value)) | Some(swiftforge_css::Value::Raw(value)) => {
                match value.trim() {
                "stretch" => Some(0),
                "flex-start" | "start" => Some(1),
                "center" => Some(2),
                "flex-end" | "end" => Some(3),
                _ => None,
                }
            }
            _ => None,
        };
        let padding = self.spacing(&style, "padding", font_size, avail_width);
        // Borders need per-side width/style/color resolution: `border` is a
        // shorthand (`1px solid #ccc`), not a spacing value.
        let resolved_border = resolve_border(&style, font_size, avail_width, color);
        let border = resolved_border.0;
        // `outline` is painted outside the border box and takes no space, so
        // nothing below subtracts it from the authored size.
        let outline = resolve_outline(&style, font_size, avail_width, color);
        // `box-sizing: border-box` measures `width`, `height`, `min-*` and `max-*`
        // from the border box: padding and border come out of the authored size
        // instead of adding to it. Every length below is therefore kept as a
        // content-box length, with the edges subtracted once here.
        let border_box = matches!(
            style.get("box-sizing"),
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                if s.trim() == "border-box"
        );
        let horizontal_edges = padding.horizontal() + border.horizontal();
        let vertical_edges = padding.vertical() + border.vertical();
        let content_size = |value: f32, edges: f32| {
            if border_box {
                (value - edges).max(0.0)
            } else {
                value
            }
        };
        let min_width = content_size(min_width, horizontal_edges);
        let max_width = if max_width.is_finite() {
            content_size(max_width, horizontal_edges)
        } else {
            max_width
        };
        let min_height = content_size(min_height, vertical_edges);
        let max_height = if max_height.is_finite() {
            content_size(max_height, vertical_edges)
        } else {
            max_height
        };

        // Resolve position offsets.
        let position = match style.get("position") {
            Some(swiftforge_css::Value::Ident(s)) if s == "relative" => 1,
            Some(swiftforge_css::Value::Ident(s)) if s == "absolute" => 2,
            Some(swiftforge_css::Value::Ident(s)) if s == "fixed" => 3,
            Some(swiftforge_css::Value::Ident(s)) if s == "sticky" => 4,
            _ => 0,
        };
        // A percentage `top`/`bottom` is a fraction of the containing block's
        // height, which is not known while the box is built (a height follows its
        // content). Keep those as fractions and resolve them when the parent is
        // placed; `left`/`right` already know their basis, the width.
        let vertical_offset = |name: &str| -> (f32, f32) {
            match style.get(name) {
                Some(swiftforge_css::Value::Length(n, swiftforge_css::LengthUnit::Percent)) => {
                    (f32::NAN, n / 100.0)
                }
                Some(v) => (v.to_px(font_size, avail_width), f32::NAN),
                None => (f32::NAN, f32::NAN),
            }
        };
        let (off_top, off_top_pct) = vertical_offset("top");
        let (off_bottom, off_bottom_pct) = vertical_offset("bottom");
        let off_left = style.get("left").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);
        let off_right = style.get("right").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN);
        let fixed = position == 3;
        // `z-index` is an integer; `auto` (the default) carries no index. Only a
        // positioned box uses it, which `stacking_context` below decides.
        let z_index = match style.get("z-index") {
            Some(swiftforge_css::Value::Number(n)) => Some(*n as i32),
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s)) => {
                let t = s.trim();
                if t == "auto" { None } else { t.parse::<i32>().ok() }
            }
            _ => None,
        };
        // `text-overflow: ellipsis` — `clip` is the default, and any other
        // keyword cuts at the edge like it.
        let text_overflow = match style.get("text-overflow") {
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                if s.contains("ellipsis") => 1,
            _ => 0,
        };

        // `Raw` counts too: a value substituted through a custom property comes
        // back as text, and dropping it would silently left-align the box.
        let text_align = match style.get("text-align") {
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                if s.trim() == "center" =>
            {
                1
            }
            Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                if s.trim() == "right" || s.trim() == "end" =>
            {
                2
            }
            _ => 0,
        };

        // A unitless `line-height` is a multiplier, not a px length.
        let line_height = resolve_line_height(&style, font_size);


        let text_decoration = style
            .get("text-decoration")
            .map(|v| match v {
                swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => {
                    s.contains("underline")
                }
                _ => false,
            })
            .unwrap_or(false);

        // `white-space`, `overflow-wrap`/`word-break`, `letter-spacing` and
        // `word-spacing` for this box's own text flow.
        let flow = text_flow(&style, font_size);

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
        // `aspect-ratio` supplies the dimension that was not authored: the ratio is
        // width / height, written `16 / 9`, `16/9` or `1.5`.
        let aspect_ratio = style
            .get("aspect-ratio")
            .and_then(|v| match v {
                swiftforge_css::Value::Number(n) => Some(*n),
                swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => {
                    let mut parts = s.split('/');
                    let first = parts.next()?.trim().parse::<f32>().ok()?;
                    match parts.next() {
                        Some(second) => {
                            let second = second.trim().parse::<f32>().ok()?;
                            (second > 0.0).then_some(first / second)
                        }
                        None => Some(first),
                    }
                }
                _ => None,
            })
            .filter(|ratio| *ratio > 0.0);
        let declared_height = style
            .get("height")
            .map(|v| v.to_px(font_size, 0.0))
            .filter(|h| *h > 0.0)
            .map(|h| content_size(h, vertical_edges));
        let declared_width = style
            .get("width")
            .map(|v| v.to_px(font_size, outer))
            .filter(|w| *w > 0.0)
            .map(|w| content_size(w, horizontal_edges));
        // A lone height plus a ratio gives the width.
        let width = declared_width
            .or_else(|| aspect_ratio.zip(declared_height).map(|(ratio, h)| h * ratio))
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
                font: font.clone(),
                runs: Vec::new(),
                color,
                background: None,
                background_gradients: Vec::new(),
                border_radius: 0.0,
                border_colors: [None; 4],
                border_styles: [0; 4],
                outline_width: 0.0,
                outline_offset: 0.0,
                outline_color: None,
                outline_style: 0,
                shadows: Vec::new(),
                flex_column: false,
                flex_wrap: false,
                justify_content: 0,
                align_items: 0,
                align_content: 0,
                align_self: None,
                min_height: 0.0,
                min_width: 0.0,
                max_width: f32::INFINITY,
                max_height: f32::INFINITY,
                gap: 0.0,
                cross_gap: 0.0,
                flex_grow: 0.0,
                flex_shrink: 1.0,
                flex_basis: None,
                text_align: 0,
                line_height: 0.0,
                margin_auto_left: false,
                margin_auto_right: false,
                text_decoration: false,
                letter_spacing: 0.0,
                word_spacing: 0.0,
                grid_columns: 1,
                grid_span: 1,
                grid_tracks: Vec::new(),
                grid_col_gap: 0.0,
                grid_row_gap: 0.0,
                image_src: String::new(),
                frame_src: String::new(),
                position: 0,
                z_index: None,
                stacking_context: false,
                fixed: false,
                text_overflow: 0,
                off_top: f32::NAN,
                off_top_pct: f32::NAN,
                off_left: f32::NAN,
                off_right: f32::NAN,
                off_bottom: f32::NAN,
                off_bottom_pct: f32::NAN,
                text: String::new(),
                lines: Vec::new(),
                children: Vec::new(),
                hidden: false,
                overflow: 0,
                columns: 0,
                column_gap: 0.0,
                tx: 0.0,
                tx_pct: 0.0,
                ty_pct: 0.0,
                ty: 0.0,
                sx: 1.0,
                sy: 1.0,
                rotate: 0.0,
                rotate_origin: (Origin::Fraction(0.5), Origin::Fraction(0.5)),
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
            font: font.clone(),
            runs: Vec::new(),
            color,
            background,
            background_gradients,
            border_radius,
            border_colors: resolved_border.1,
            border_styles: resolved_border.2,
            outline_width: outline.width,
            outline_offset: outline.offset,
            outline_color: outline.color,
            outline_style: outline.style,
            shadows: resolve_shadows(&style, font_size, avail_width, color),
            flex_column: false,
            flex_wrap: false,
            justify_content: 0,
            align_items: 0,
            align_content: 0,
            align_self,
            min_height,
            min_width,
            max_width,
            max_height,
            gap: 0.0,
            cross_gap: 0.0,
            flex_grow,
            flex_shrink,
            flex_basis,
            text_align,
            line_height,
            margin_auto_left,
            margin_auto_right,
            text_decoration,
            letter_spacing: flow.letter_spacing,
            word_spacing: flow.word_spacing,
            grid_columns,
            grid_span: parse_grid_span(style.get("grid-column")),
            grid_tracks: Vec::new(),
            grid_col_gap,
            grid_row_gap,
            image_src,
            frame_src: String::new(),
            position,
            z_index,
            stacking_context: false,
            fixed,
            text_overflow,
            off_top,
            off_top_pct,
            off_left,
            off_right,
            off_bottom,
            off_bottom_pct,
            text: String::new(),
            lines: Vec::new(),
            children: Vec::new(),
            hidden: false,
            overflow: 0,
            columns: 0,
            column_gap: 0.0,
            tx: 0.0,
            tx_pct: 0.0,
            ty_pct: 0.0,
            ty: 0.0,
            sx: 1.0,
            sy: 1.0,
            rotate: 0.0,
            rotate_origin: (Origin::Fraction(0.5), Origin::Fraction(0.5)),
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
            let measure_w = measure_width(measure, width);
            let runs = [TextRunSpec {
                start: 0,
                end: text.len(),
                font: font.clone(),
                color,
                font_size,
                letter_spacing: flow.letter_spacing,
                word_spacing: flow.word_spacing,
            }];
            layout.lines = self.line_break(&text, &runs, font_size, line_height, measure_w, flow);
            layout.rect.height = self.text_height(&layout.lines, font_size);
            if width <= 0.0 {
                layout.rect.width = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
            }
            return layout;
        }
        // An `<iframe>` is a replaced box whose content is another document.
        // It gets the HTML default 300x150 unless width/height say otherwise;
        // CSS width/height below override both, as they do for images.
        let is_frame = node.tag() == Some("iframe");
        if is_frame {
            layout.kind = BoxKind::Frame;
            layout.frame_src = node
                .attributes()
                .get("src")
                .map(|s| s.to_string())
                .unwrap_or_default();
            let attr_w = node.attributes().get("width").and_then(|w| w.parse::<f32>().ok());
            let attr_h = node.attributes().get("height").and_then(|h| h.parse::<f32>().ok());
            layout.rect.width = attr_w.filter(|w| *w > 0.0).unwrap_or(300.0);
            layout.rect.height = attr_h.filter(|h| *h > 0.0).unwrap_or(150.0);
            layout.children.clear();
        }
        let is_image = node.tag() == Some("img") || node.tag() == Some("svg");
        let is_canvas = node.tag() == Some("canvas");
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

        // A `<canvas>` is a replaced box. Its backing store is the
        // `width`/`height` attribute pair (300x150 by default), and a CSS size
        // wins over that pair, as in a browser. Fallback content is never laid
        // out: the engine always gives a canvas a context.
        if is_canvas {
            layout.kind = BoxKind::Canvas;
            let attr = |name: &str| {
                node.attributes()
                    .get(name)
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| *v > 0.0)
            };
            let css_w = style.get("width").is_some() && layout.rect.width > 0.0;
            let css_h = style.get("height").is_some() && layout.rect.height > 0.0;
            layout.rect.width = if css_w {
                layout.rect.width
            } else {
                attr("width").unwrap_or(300.0)
            };
            layout.rect.height = if css_h {
                layout.rect.height
            } else {
                attr("height").unwrap_or(150.0)
            };
            layout.image_src.clear();
            layout.children.clear();
        }

        // Flex container: lay out children in a row/column.
        // Tables place their rows and cells themselves, in two dimensions.
        if display == "table" || display == "inline-table" {
            return self.build_table(id, &style, width, font_size, &layout, pct_basis);
        }

        if display == "flex" || display == "inline-flex" {
            return self.build_flex(id, &style, width, font_size, &layout, pct_basis);
        }

        // Element: recurse into children, building block/inline children.
        let child_ids: Vec<NodeId> = node.children().to_vec();
        let mut cursor_y = 0.0;
        // Consecutive inline fragments (text nodes, spans, links) form one text
        // stream so they wrap together instead of each becoming its own line.
        let mut inline_buf = String::new();
        // Styles of the stretches in `inline_buf`, so a bold span stays bold.
        let mut inline_runs: Vec<TextRunSpec> = Vec::new();
        let block_run = TextRunSpec {
            start: 0,
            end: 0,
            font: font.clone(),
            color,
            font_size,
            letter_spacing: flow.letter_spacing,
            word_spacing: flow.word_spacing,
        };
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
                    &mut layout, &mut inline_buf, &mut inline_runs, font_size, line_height, &font,
                    measure, width, color, text_align, flow, &mut cursor_y,
                );
                let mut child_avail = width;
                if !grid_sizes.is_empty() {
                    let cols = grid_sizes.len();
                    let span = parse_grid_span(self.style(child).and_then(|s| s.get("grid-column")))
                        .clamp(1, cols as u32) as usize;
                    // Wrap exactly as `position_grid` does: an item that does not
                    // fit the rest of the row starts the next one, so the width it
                    // is measured at here is the width it is finally placed at.
                    let mut start = grid_col.min(cols - 1);
                    if start + span > cols {
                        start = 0;
                    }
                    let take = span.min(cols - start);
                    child_avail = grid_sizes[start..start + take].iter().sum::<f32>()
                        + grid_col_gap * (take.saturating_sub(1)) as f32;
                    grid_col = (start + take) % cols;
                }
                let child_box = self.build_box(child, child_avail, cursor_y, pct_basis, measure);
                // Absolutely/fixed-positioned children are out of flow and must
                // not contribute to the parent's content height.
                if child_box.position != 2 && child_box.position != 3 {
                    // Adjoining vertical margins collapse into one gap: the
                    // previous in-flow child's bottom margin replaces this
                    // one's top margin instead of adding to it.
                    // `position_children` repeats the same rule when it places
                    // the boxes, so the height and the positions agree.
                    let prev_bottom = layout
                        .children
                        .iter()
                        .rev()
                        .find(|c| c.position != 2 && c.position != 3)
                        .map(|c| c.margin.bottom);
                    let gap = match prev_bottom {
                        Some(bottom) => {
                            crate::tree::collapse_vertical_margins(bottom, child_box.margin.top)
                        }
                        None => child_box.margin.top,
                    };
                    cursor_y += gap
                        + child_box.rect.height
                        + child_box.padding.vertical()
                        + child_box.border.vertical();
                }
                layout.children.push(child_box);
            } else {
                // Inline/text child: append to the current text stream.
                self.collect_inline(child, &mut inline_buf, &mut inline_runs, &block_run);
            }
        }
        self.flush_inline_text(
            &mut layout, &mut inline_buf, &mut inline_runs, font_size, line_height, &font,
            measure, width, color, text_align, flow, &mut cursor_y,
        );

        // Generate ::before / ::after content as text children.
        for (key, is_before) in [("__before:content", true), ("__after:content", false)] {
            if let Some(v) = style.get(key) {
                let raw = match v { swiftforge_css::Value::Ident(s) => s.clone(), swiftforge_css::Value::Raw(s) => s.clone(), _ => String::new() };
                let t = raw.trim().trim_matches('"').to_string();
                if !t.is_empty() && t != "none" {
                    let runs = [TextRunSpec {
                        start: 0,
                        end: t.len(),
                        font: font.clone(),
                        color,
                        font_size,
                        letter_spacing: flow.letter_spacing,
                        word_spacing: flow.word_spacing,
                    }];
                    let lines = self.line_break(
                        &t,
                        &runs,
                        font_size,
                        line_height,
                        measure_width(measure, width),
                        flow,
                    );
                    let h = self.text_height(&lines, font_size);
                    let w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
                    let tb = make_text_box(t, lines, w, h, font_size, line_height, color, font.clone());
                    if is_before { layout.children.insert(0, tb); } else { layout.children.push(tb); }
                }
            }
        }

        // Intrinsic (max-content) width for flex/grid items built with width<=0.
        // Image boxes have no children to measure; their size was already set
        // from width/height attributes (or the fallback) above.
        if width <= 0.0 && !is_image && !is_frame {
            let child_w = layout.children.iter()
                .filter(|c| c.position != 2 && c.position != 3)
                .map(|c| c.rect.width + c.padding.horizontal() + c.border.horizontal() + c.margin.horizontal())
                .fold(0.0f32, f32::max);
            let text_w = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
            layout.rect.width = child_w.max(text_w);
        }

        // The last in-flow child's bottom margin still counts towards this
        // box's height: a parent's own bottom margin does not collapse with it
        // yet, so dropping it would under-size the box that holds it.
        if declared_height.is_none() {
            if let Some(last) = layout
                .children
                .iter()
                .rev()
                .find(|c| c.position != 2 && c.position != 3)
            {
                cursor_y += last.margin.bottom;
            }
        }

        // Explicit height overrides content height.
        // A width plus a ratio gives the height; the ratio also beats an image's
        // intrinsic height, as it does in CSS.
        let content_h = declared_height.unwrap_or_else(|| match aspect_ratio {
            Some(ratio) => width / ratio,
            // Replaced boxes keep the height their content decided: an image its
            // decoded size, a canvas its `height` attribute or CSS size.
            None if is_image || is_frame || is_canvas => layout.rect.height,
            None => cursor_y,
        });
        layout.rect.height = content_h.min(max_height).max(min_height);
        // Explicit width overrides content/intrinsic width (e.g. width:100%).
        // Percentages resolve against the available width, not the viewport: in
        // an intrinsic (width-0) container `width:100%` is indefinite, not 1280px.
        let explicit_w = declared_width;
        if let Some(w) = explicit_w {
            layout.rect.width = w;
        }
        // min-width/max-width bound the used width (they beat the authored width,
        // and min wins when the two cross).
        layout.rect.width = layout.rect.width.min(max_width).max(min_width);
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
        // Multi-column: how many columns this box asks for, resolved once its
        // content width is final. The fragmentation itself runs after the
        // children are positioned (`tree/columns.rs`), because a column's place
        // depends on the box's content origin. A box with an explicit height is
        // left alone: it would overflow its columns rather than balance them.
        if declared_height.is_none() && !inline_hidden {
            let gap = columns::column_gap(&style, font_size, layout.rect.width);
            layout.column_gap = gap;
            layout.columns = columns::column_count(&style, layout.rect.width, gap)
                .filter(|count| *count >= 2)
                .unwrap_or(0) as u8;
        }
        // visibility:hidden — skip painting this box (children may override).
        layout.hidden = inline_hidden || matches!(style.get("visibility"), Some(swiftforge_css::Value::Ident(s)) if s.trim() == "hidden");
        // `overflow: hidden` (or `clip`) clips the box's content to its padding
        // box. The children keep their layout, so the clip is a paint-time thing.
        // `auto`/`scroll` only name a scroll container for now (`overflow_mode`).
        layout.overflow = overflow_mode(&style);
        // `text-overflow` only has an effect on a clipped box, and only on a
        // line that does not wrap: a single line. `flush_inline_text` built the
        // text boxes already, so the ellipsis is applied here, once the box's
        // own overflow is known.
        layout.text_overflow = text_overflow;
        if layout.overflow == 1 && layout.text_overflow == 1 && !layout.hidden {
            self.ellipsize_text_children(&mut layout);
        }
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
        let (tx, ty, tx_pct, ty_pct, tsx, tsy, rotate) =
            parse_transform(style.get("transform"), font_size, pct_basis);
        layout.tx = tx; layout.ty = ty; layout.sx = tsx; layout.sy = tsy;
        layout.tx_pct = tx_pct; layout.ty_pct = ty_pct;
        layout.rotate = rotate;
        layout.rotate_origin = parse_transform_origin(&style, font_size);
        layout.opacity = match style.get("opacity") { Some(swiftforge_css::Value::Number(n)) => *n, _ => 1.0 };
        // A stacking context paints its whole subtree as one unit, so nothing
        // inside can be lifted past a sibling of the context by its own
        // `z-index`: a positioned box with a `z-index`, an `opacity` below 1,
        // or a `transform`.
        let transformed = tx != 0.0 || ty != 0.0 || tsx != 1.0 || tsy != 1.0 || rotate != 0.0;
        layout.stacking_context = (position != 0 && z_index.is_some())
            || layout.opacity < 1.0
            || transformed;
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
                    let runs = [TextRunSpec {
                        start: 0,
                        end: t.len(),
                        font: font.clone(),
                        color: (0x80, 0x80, 0x80),
                        font_size,
                        letter_spacing: flow.letter_spacing,
                        word_spacing: flow.word_spacing,
                    }];
                    layout.lines =
                        self.line_break(&t, &runs, font_size, line_height, avail, flow);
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
}
