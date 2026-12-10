use super::*;

/// Parse `grid-template-columns` into track sizes. Positive = px, negative = -fr, 0 = auto.
pub(crate) fn parse_grid_tracks(value: Option<&swiftforge_css::Value>, font_size: f32, basis: f32) -> Vec<f32> {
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
pub(crate) fn parse_grid_columns(value: Option<&swiftforge_css::Value>) -> u32 {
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
pub(crate) fn position_grid(
    plant: &mut LayoutBox,
    content_x: f32,
    content_y: f32,
    cb_height: f32,
) {
    let child_cb_height = if plant.position != 0 {
        plant.rect.height
    } else {
        cb_height
    };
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
    // `grid_row_gap` has already fallen back to the `gap` shorthand in
    // `tree/builder.rs`; a bare `column-gap` must not leak into the row gap.
    let row_gap = plant.grid_row_gap;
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
        position_children(child, cx, cy, child_cb_height);
    }
    let total_height = row_y.last().copied().unwrap_or(0.0) + row_heights.last().copied().unwrap_or(0.0);
    plant.rect.height = total_height.max(plant.rect.height);
}

/// Resolve column track sizes (negative = fr, 0 = auto) against the container.
pub(crate) fn resolved_track_sizes(tracks: &[f32], columns: u32, container_w: f32, gap: f32) -> Vec<f32> {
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
pub(crate) fn parse_grid_span(value: Option<&swiftforge_css::Value>) -> u32 {
    let s = match value {
        Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        // A bare number is a *start line*, not a span. Start lines are not
        // placed yet, so the item stays one track wide.
        Some(swiftforge_css::Value::Number(_)) => return 1,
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
