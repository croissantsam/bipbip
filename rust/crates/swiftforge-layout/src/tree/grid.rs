use super::*;

/// One named area's rectangle in `grid-template-areas`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AreaRect {
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
}

/// Parse a track list (`grid-template-columns` or `grid-template-rows`) into
/// track specs. Positive = px, negative = -fr (still the old encoding for
/// callers that only need resolved sizes), 0 = auto. `minmax()` keeps its
/// minimum in [`GridTrack::min`].
pub(crate) fn parse_grid_tracks(
    value: Option<&swiftforge_css::Value>,
    font_size: f32,
    basis: f32,
) -> Vec<GridTrack> {
    let Some(text) = value_text(value) else { return Vec::new() };
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let mut tokens = Vec::new();
    expand_tracks(text, &mut tokens);
    tokens
        .iter()
        .map(|token| parse_track(token, font_size, basis))
        .collect()
}

/// Parse `grid-template-areas` into a row-major matrix. Each quoted string is
/// one row; whitespace separates its cells. `none` and an empty value declare
/// no areas.
pub(crate) fn parse_grid_areas(value: Option<&swiftforge_css::Value>) -> Vec<Vec<String>> {
    let Some(text) = value_text(value) else { return Vec::new() };
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        match quote {
            Some(q) if ch == q => {
                let cells = row_cells(&current);
                if !cells.is_empty() {
                    rows.push(cells);
                }
                current.clear();
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            _ => {}
        }
    }
    rows
}

/// The area name an item's `grid-area` names, lowercased. A four-value
/// `grid-area` or `auto` names no template area, so it answers empty.
pub(crate) fn grid_area_name(style: Option<&ComputedStyle>) -> String {
    let Some(text) = style.and_then(|s| value_text(s.get("grid-area"))) else {
        return String::new();
    };
    let name = text
        .trim()
        .split(|c: char| c == '/' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if name == "auto" || name.parse::<f32>().is_ok() {
        String::new()
    } else {
        name
    }
}

/// The rectangle a named area covers: the bounding box of every cell that
/// carries its name.
pub(crate) fn area_rect(areas: &[Vec<String>], name: &str) -> Option<AreaRect> {
    if name.is_empty() {
        return None;
    }
    let mut min_row = usize::MAX;
    let mut min_col = usize::MAX;
    let mut max_row = 0usize;
    let mut max_col = 0usize;
    let mut found = false;
    for (row, cells) in areas.iter().enumerate() {
        for (col, cell) in cells.iter().enumerate() {
            if cell.eq_ignore_ascii_case(name) {
                found = true;
                min_row = min_row.min(row);
                min_col = min_col.min(col);
                max_row = max_row.max(row);
                max_col = max_col.max(col);
            }
        }
    }
    found.then(|| AreaRect {
        row: min_row,
        column: min_col,
        rows: max_row - min_row + 1,
        columns: max_col - min_col + 1,
    })
}

/// The number of columns `grid-template-columns` names, or one. Neither basis
/// changes a track count, so the tracks are parsed and dropped.
pub(crate) fn parse_grid_columns(value: Option<&swiftforge_css::Value>) -> u32 {
    parse_grid_tracks(value, 0.0, 0.0).len().max(1) as u32
}

/// The column count a `grid-template-areas` matrix asks for: its widest row.
pub(crate) fn area_columns(areas: &[Vec<String>]) -> u32 {
    areas.iter().map(|row| row.len()).max().unwrap_or(0) as u32
}

/// Position grid children into resolved column tracks. Items that name a
/// `grid-area` sit in its cells; the rest are auto-placed row-major into the
/// cells no named item took.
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
    // A subgrid has no tracks of its own: its children were measured against the
    // parent's columns when the box was built (`builder/children.rs`), so only
    // their place in the rows is left to decide.
    if plant.grid_subgrid {
        position_subgrid(plant, content_x, content_y, child_cb_height);
        return;
    }
    let cols = if !plant.grid_tracks.is_empty() {
        plant.grid_tracks.len()
    } else {
        plant.grid_columns.max(1) as usize
    }
    .max(1);
    let gap = plant.grid_col_gap;
    let sizes = resolved_track_sizes(
        &plant.grid_tracks,
        plant.grid_columns,
        plant.rect.width.max(0.0),
        gap,
    );
    let n = plant.children.len();
    if n == 0 { return; }

    // An item either names an area (placed first) or is auto-placed below.
    let mut placement: Vec<Option<(usize, usize)>> = vec![None; n];
    let mut spans: Vec<(usize, usize)> = plant
        .children
        .iter()
        .map(|child| (1usize, (child.grid_span as usize).clamp(1, cols)))
        .collect();
    for (i, child) in plant.children.iter().enumerate() {
        if let Some(area) = area_rect(&plant.grid_areas, &child.grid_area) {
            placement[i] = Some((area.row, area.column.min(cols - 1)));
            spans[i] = (area.rows.max(1), area.columns.clamp(1, cols));
        }
    }

    let mut occupied: Vec<Vec<bool>> = Vec::new();
    for (i, at) in placement.iter().enumerate() {
        if let Some((row, col)) = *at {
            let (row_span, col_span) = spans[i];
            mark_cells(&mut occupied, row, col, row_span, col_span, cols);
        }
    }
    let mut row = 0usize;
    let mut col = 0usize;
    for i in 0..n {
        if placement[i].is_some() { continue; }
        let (row_span, col_span) = spans[i];
        loop {
            if col + col_span > cols {
                row += 1;
                col = 0;
                continue;
            }
            if cells_are_free(&occupied, row, col, row_span, col_span, cols) {
                break;
            }
            col += 1;
            if col >= cols {
                row += 1;
                col = 0;
            }
        }
        placement[i] = Some((row, col));
        mark_cells(&mut occupied, row, col, row_span, col_span, cols);
        col += col_span;
        if col >= cols {
            row += 1;
            col = 0;
        }
    }

    let mut rows = plant.grid_row_tracks.len().max(occupied.len()).max(1);
    for (i, at) in placement.iter().enumerate() {
        if let Some((row, _)) = *at {
            rows = rows.max(row + spans[i].0);
        }
    }
    // Row heights: the tallest item that starts in the row, unless the author
    // gave the row an explicit height, which is exact (content overflows it).
    let mut row_heights = vec![0.0f32; rows];
    for (i, at) in placement.iter().enumerate() {
        let Some((row, _)) = *at else { continue };
        let child = &plant.children[i];
        let height = child.rect.height
            + child.margin.vertical()
            + child.padding.vertical()
            + child.border.vertical();
        if height > row_heights[row] {
            row_heights[row] = height;
        }
    }
    for (r, track) in plant.grid_row_tracks.iter().enumerate() {
        if track.fixed > 0.0 {
            row_heights[r] = track.fixed.max(track.min);
        } else if track.min > 0.0 {
            // An `fr` row has no definite height to share, so it sizes to its
            // content but never below its `minmax()` minimum.
            row_heights[r] = row_heights[r].max(track.min);
        }
    }
    // `grid_row_gap` has already fallen back to the `gap` shorthand in
    // `tree/builder.rs`; a bare `column-gap` must not leak into the row gap.
    let row_gap = plant.grid_row_gap;
    let mut row_y = Vec::with_capacity(rows);
    let mut acc = 0.0;
    for height in &row_heights {
        row_y.push(acc);
        acc += height + row_gap;
    }
    // x offsets per column
    let mut col_x = Vec::with_capacity(cols);
    let mut xacc = 0.0;
    for size in &sizes {
        col_x.push(xacc);
        xacc += size + gap;
    }
    for (i, child) in plant.children.iter_mut().enumerate() {
        let Some((row, col)) = placement[i] else { continue };
        let span = spans[i].1.min(cols - col);
        let track_w: f32 = sizes[col..col + span].iter().sum::<f32>() + gap * (span - 1) as f32;
        child.rect.width = (track_w
            - child.margin.horizontal()
            - child.padding.horizontal()
            - child.border.horizontal())
        .max(0.0);
        child.rect.x = content_x + col_x[col] + child.margin.left + child.padding.left + child.border.left;
        child.rect.y = content_y + row_y[row] + child.margin.top + child.padding.top + child.border.top;
        let cx = child.rect.x;
        let cy = child.rect.y;
        position_children(child, cx, cy, child_cb_height);
    }
    let total_height = row_y.last().copied().unwrap_or(0.0) + row_heights.last().copied().unwrap_or(0.0);
    plant.rect.height = total_height.max(plant.rect.height);
}

/// Stack a subgrid's children on the columns it inherited from its parent.
///
/// Their widths came out of those columns at build time, so a row is just the
/// children in source order, each after the previous one and one inherited gap
/// apart, `grid_columns` of them per row. A row is as tall as its tallest
/// child, and the box grows to hold every row.
fn position_subgrid(plant: &mut LayoutBox, content_x: f32, content_y: f32, cb_height: f32) {
    let cols = (plant.grid_columns as usize).max(1);
    let gap = plant.grid_col_gap.max(0.0);
    let row_gap = plant.grid_row_gap;
    let n = plant.children.len();
    if n == 0 {
        return;
    }
    let mut y = content_y;
    for row in 0..n.div_ceil(cols) {
        let mut x = content_x;
        let mut row_height: f32 = 0.0;
        let end = ((row + 1) * cols).min(n);
        for i in row * cols..end {
            let child = &mut plant.children[i];
            let outer_w = child.rect.width
                + child.margin.horizontal()
                + child.padding.horizontal()
                + child.border.horizontal();
            let outer_h = child.rect.height
                + child.margin.vertical()
                + child.padding.vertical()
                + child.border.vertical();
            child.rect.x = x + child.margin.left + child.padding.left + child.border.left;
            child.rect.y = y + child.margin.top + child.padding.top + child.border.top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy, cb_height);
            x += outer_w + gap;
            row_height = row_height.max(outer_h);
        }
        y += row_height + row_gap;
    }
    // The loop adds a row gap after the last row, which the height must not
    // count.
    plant.rect.height = plant.rect.height.max(y - content_y - row_gap);
}

/// The tracks a subgrid takes from its parent grid: the parent's columns from
/// `start`, `span` of them, resolved against the subgrid's own width.
///
/// The slice is resolved against the space the subgrid itself was given, so a
/// subgrid that covers every parent track gets exactly the parent's sizes, and
/// one that covers only some of them gets the same proportions for `px` and
/// `fr` tracks. A `minmax()` minimum mixed across the slice can differ by a few
/// px from the parent's own resolution.
pub(crate) fn subgrid_tracks(
    parent_specs: &[GridTrack],
    start: usize,
    span: usize,
    width: f32,
    gap: f32,
) -> Vec<f32> {
    if parent_specs.is_empty() || span == 0 {
        return Vec::new();
    }
    let start = start.min(parent_specs.len() - 1);
    let end = start + span.min(parent_specs.len() - start);
    resolved_track_sizes(
        &parent_specs[start..end],
        (end - start) as u32,
        width,
        gap,
    )
}

/// Where a `grid-column` value puts an item in its container: the column it
/// starts at (0-based) and how many columns it spans. `span n` leaves the start
/// to auto-placement, so it answers column 0.
pub(crate) fn grid_column_start(value: Option<&swiftforge_css::Value>) -> (usize, usize) {
    let Some(text) = value_text(value) else {
        return (0, 1);
    };
    let s = text.replace(' ', "");
    if let Some(rest) = s.strip_prefix("span") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return (0, digits.parse::<usize>().unwrap_or(1).max(1));
    }
    if let Some((a, b)) = s.split_once('/') {
        let start: usize = a.parse().unwrap_or(1).max(1);
        let end: usize = b.parse().unwrap_or(start + 1).max(start + 1);
        return (start - 1, end - start);
    }
    match s.parse::<usize>() {
        Ok(line) => (line.saturating_sub(1), 1),
        Err(_) => (0, 1),
    }
}

/// A container's `column-gap`, from `column-gap` or from `gap` (whose second
/// value is the column gap; a single value sets both).
pub(crate) fn column_gap(style: &ComputedStyle, font_size: f32, basis: f32) -> Option<f32> {
    // A single length is stored as a typed value (`20px` is a `Length`), not as
    // text, so both forms are read.
    fn px(value: &swiftforge_css::Value, font_size: f32, basis: f32) -> Option<f32> {
        match value {
            swiftforge_css::Value::Length(..) | swiftforge_css::Value::Number(..) => {
                Some(value.to_px(font_size, basis))
            }
            other => value_text(Some(other)).and_then(|text| px_length(&text, font_size, basis)),
        }
    }
    if let Some(gap) = style.get("column-gap").and_then(|v| px(v, font_size, basis)) {
        return Some(gap);
    }
    let text = value_text(style.get("gap"))?;
    let parts: Vec<&str> = text.split_whitespace().collect();
    let column = parts.get(1).or_else(|| parts.first())?;
    px_length(column, font_size, basis)
}

/// Resolve column track specs (px, `fr`, auto) against the container.
pub(crate) fn resolved_track_sizes(
    tracks: &[GridTrack],
    columns: u32,
    container_w: f32,
    gap: f32,
) -> Vec<f32> {
    let count = if tracks.is_empty() {
        columns.max(1) as usize
    } else {
        tracks.len()
    }
    .max(1);
    let specs: Vec<GridTrack> = if tracks.is_empty() {
        vec![GridTrack::auto(); count]
    } else {
        tracks.to_vec()
    };
    let total_gap = gap * count.saturating_sub(1) as f32;
    let definite: f32 = specs
        .iter()
        .filter(|track| track.fixed > 0.0)
        .map(|track| track.fixed.max(track.min))
        .sum();
    let free = (container_w - definite - total_gap).max(0.0);
    let flex_total: f32 = specs.iter().map(|track| track.flex).sum();
    if flex_total > 0.0 {
        // `fr` shares come after every flex track's own minimum is reserved, so
        // `minmax(80px, 1fr)` never drops below 80 px.
        let reserved: f32 = specs
            .iter()
            .filter(|track| track.flex > 0.0)
            .map(|track| track.min)
            .sum();
        let flex_free = (free - reserved).max(0.0);
        specs
            .iter()
            .map(|track| {
                if track.flex > 0.0 {
                    track.min + flex_free * track.flex / flex_total
                } else if track.fixed > 0.0 {
                    track.fixed.max(track.min)
                } else {
                    0.0
                }
            })
            .collect()
    } else {
        let auto_count = specs.iter().filter(|track| track.fixed <= 0.0).count();
        let share = if auto_count > 0 { free / auto_count as f32 } else { 0.0 };
        specs
            .iter()
            .map(|track| {
                if track.fixed > 0.0 {
                    track.fixed.max(track.min)
                } else {
                    share
                }
            })
            .collect()
    }
}

/// Parse `grid-column` into the number of tracks the item spans.
pub(crate) fn parse_grid_span(value: Option<&swiftforge_css::Value>) -> u32 {
    let Some(text) = value_text(value) else { return 1 };
    let s = text.replace(' ', "");
    if let Some(rest) = s.strip_prefix("span") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().unwrap_or(1).max(1);
    }
    if let Some((a, b)) = s.split_once('/') {
        let a: u32 = a.parse().unwrap_or(1);
        let b: u32 = b.parse().unwrap_or(1);
        return b.saturating_sub(a).max(1);
    }
    // A bare number is a *start line*, not a span. Start lines are not placed
    // yet, so the item stays one track wide.
    1
}

fn value_text(value: Option<&swiftforge_css::Value>) -> Option<String> {
    match value? {
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => Some(s.clone()),
        _ => None,
    }
}

fn row_cells(row: &str) -> Vec<String> {
    row.split_whitespace()
        .map(|cell| cell.to_ascii_lowercase())
        .collect()
}

/// Expand `repeat(N, <track list>)` into its tracks, keeping every other token
/// as written. `auto-fill`/`auto-fit` are not modelled: they are read as one
/// repetition, the limit `docs/standards/layout.md` states.
fn expand_tracks(text: &str, out: &mut Vec<String>) {
    for token in split_top_level(text, None) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let repeat = token
            .strip_prefix("repeat(")
            .and_then(|rest| rest.strip_suffix(')'));
        if let Some(inner) = repeat {
            let parts = split_top_level(inner, Some(','));
            if parts.len() == 2 {
                let count: usize = parts[0].trim().parse().unwrap_or(1);
                let mut nested = Vec::new();
                expand_tracks(parts[1].trim(), &mut nested);
                for _ in 0..count.max(1) {
                    out.extend(nested.iter().cloned());
                }
                continue;
            }
        }
        out.push(token.to_string());
    }
}

/// Split on `separator`, or on whitespace when it is `None`, ignoring the
/// separators inside a function's parentheses.
fn split_top_level(text: &str, separator: Option<char>) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = (depth - 1).max(0);
                current.push(ch);
            }
            c if depth == 0 && separator.map_or(c.is_whitespace(), |sep| c == sep) => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn parse_track(token: &str, font_size: f32, basis: f32) -> GridTrack {
    let token = token.trim();
    if let Some(inner) = token
        .strip_prefix("minmax(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts = split_top_level(inner, Some(','));
        let min = parts
            .first()
            .map(|part| track_minimum(part, font_size, basis))
            .unwrap_or(0.0);
        let (fixed, flex) = parts
            .get(1)
            .map(|part| track_extent(part, font_size, basis))
            .unwrap_or((0.0, 0.0));
        return GridTrack { min, fixed, flex };
    }
    let (fixed, flex) = track_extent(token, font_size, basis);
    GridTrack { min: fixed, fixed, flex }
}

/// The `fr` weight or fixed px size of one track value; `auto` is neither.
fn track_extent(token: &str, font_size: f32, basis: f32) -> (f32, f32) {
    let token = token.trim();
    if let Some(fr) = token.strip_suffix("fr") {
        let weight: f32 = fr.trim().parse().unwrap_or(1.0);
        return (0.0, weight.max(0.0));
    }
    match px_length(token, font_size, basis) {
        Some(px) => (px, 0.0),
        None => (0.0, 0.0),
    }
}

/// The minimum of a `minmax()` argument: a length, and 0 for `auto`.
fn track_minimum(token: &str, font_size: f32, basis: f32) -> f32 {
    match token.trim() {
        "auto" | "min-content" | "max-content" => 0.0,
        length => px_length(length, font_size, basis).unwrap_or(0.0),
    }
}

fn px_length(token: &str, font_size: f32, basis: f32) -> Option<f32> {
    let token = token.trim();
    if let Some(px) = token.strip_suffix("px") {
        return px.trim().parse().ok();
    }
    if let Some(pct) = token.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|n| n / 100.0 * basis);
    }
    if let Some(em) = token.strip_suffix("rem") {
        return em.trim().parse::<f32>().ok().map(|n| n * 16.0);
    }
    if let Some(em) = token.strip_suffix("em") {
        return em.trim().parse::<f32>().ok().map(|n| n * font_size);
    }
    token.parse().ok()
}

fn mark_cells(
    occupied: &mut Vec<Vec<bool>>,
    row: usize,
    col: usize,
    rows: usize,
    columns: usize,
    cols: usize,
) {
    while occupied.len() < row + rows {
        occupied.push(vec![false; cols]);
    }
    for r in row..row + rows {
        for c in col..(col + columns).min(cols) {
            occupied[r][c] = true;
        }
    }
}

fn cells_are_free(
    occupied: &[Vec<bool>],
    row: usize,
    col: usize,
    rows: usize,
    columns: usize,
    cols: usize,
) -> bool {
    if col + columns > cols {
        return false;
    }
    for r in row..row + rows {
        for c in col..col + columns {
            if occupied
                .get(r)
                .and_then(|cells| cells.get(c))
                .copied()
                .unwrap_or(false)
            {
                return false;
            }
        }
    }
    true
}
