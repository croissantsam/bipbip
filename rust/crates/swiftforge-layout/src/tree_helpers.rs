/// Resolve per-side border widths and color from longhands, the
/// `border-width`/`border-style`/`border-color` shorthands and the `border`
/// shorthand itself. A side only exists when its style is not `none`.
/// Resolve a box's background paint (the `background-color` layer). Gradient
/// layers are resolved separately by [`resolve_gradients`] and painted on top.
fn resolve_background(style: &ComputedStyle) -> Option<(u8, u8, u8, f32)> {
    if let Some(c) = style.get("background-color").and_then(|v| v.to_rgba()) {
        return Some(c);
    }
    let shorthand = style.get("background").and_then(css_text)?;
    if shorthand.to_ascii_lowercase().contains("gradient(") {
        return None;
    }
    style
        .get("background")
        .and_then(|v| v.to_rgba())
        .or_else(|| {
            let first = pick_shorthand(&shorthand, 0);
            swiftforge_css::parse_value(first.trim()).and_then(|v| v.to_rgba())
        })
}

/// Resolve `background-image` (or a gradient in the `background` shorthand) to
/// its gradient layers, topmost first.
fn resolve_gradients(style: &ComputedStyle) -> Vec<swiftforge_css::Gradient> {
    for prop in ["background-image", "background"] {
        let Some(text) = style.get(prop).and_then(css_text) else { continue };
        if !swiftforge_css::gradient::has_gradient(&text) {
            continue;
        }
        let layers = swiftforge_css::gradient::parse_background_image(&text);
        if !layers.is_empty() {
            return layers;
        }
    }
    Vec::new()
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
