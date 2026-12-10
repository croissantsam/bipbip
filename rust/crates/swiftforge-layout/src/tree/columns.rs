//! Multi-column fragmentation: `column-count` / `column-width` on a block whose
//! content is one text stream.
//!
//! The engine lays the paragraph out as one tall column and then *fragments* it:
//! the lines are split into runs of equal height and each run becomes a column
//! box of its own. Fragmentation after layout is what keeps one line-breaking
//! implementation: the columns agree with the single-column layout by
//! construction, because they are its own lines, cut at line boundaries.
//!
//! It runs at the end of `position_children`, after the box's children are in
//! absolute coordinates and before the parent adds the box's height to the flow,
//! so the block after a multi-column box starts where the columns end. The count
//! and the gap were resolved from the cascade where the style was read
//! (`LayoutBox::columns`, `LayoutBox::column_gap`), because that is the only
//! place the computed style is still at hand.
//!
//! What is fragmented, stated rather than hidden: a box whose only child is one
//! text box (a paragraph, or a heading). A box with block children, floats or an
//! explicit height keeps its content in one column — the brief's test is the
//! paragraph, and pretending to fragment blocks would be a second layout model.
//!
//! The text box's `text`, its line ranges and its run pieces are re-based to each
//! column, so the painter still reads `text[line.start..line.end]` and finds the
//! words that column holds.

use super::*;
use crate::Rect;

/// Split a one-paragraph box into its columns, if it asked for any.
///
/// Answers whether it fragmented, for a caller that wants to know; the flow only
/// needs the height it leaves behind.
pub(crate) fn fragment(layout: &mut LayoutBox) -> bool {
    let count = layout.columns as usize;
    if count < 2 || layout.children.len() != 1 {
        return false;
    }
    let available = layout.rect.width;
    let gap = layout.column_gap;
    let column_width = (available - gap * (count - 1) as f32) / count as f32;
    if column_width <= 1.0 {
        return false;
    }
    let first = &layout.children[0];
    if first.kind != BoxKind::Text || first.hidden || first.lines.len() < count {
        return false;
    }

    let breaks = balance(&first.lines, count);
    let mut columns: Vec<LayoutBox> = Vec::with_capacity(count);
    for (index, pair) in breaks.windows(2).enumerate() {
        let (from, to) = (pair[0], pair[1]);
        if from >= to {
            continue;
        }
        let mut column = first.clone();
        let text_start = first.lines[from].start;
        let text_end = first.lines[to - 1].end;
        column.text = first.text[text_start..text_end].to_string();
        let top = first.lines[from].y;
        column.lines = first.lines[from..to]
            .iter()
            .map(|line| {
                let mut line = line.clone();
                line.y -= top;
                line.start -= text_start;
                line.end -= text_start;
                for piece in &mut line.pieces {
                    piece.start -= text_start;
                    piece.end -= text_start;
                }
                line
            })
            .collect();
        // A run that sat across the break is clipped to the part this column
        // holds, so a bold or coloured span keeps its face on both sides.
        column.runs = first
            .runs
            .iter()
            .filter_map(|spec| {
                let start = spec.start.max(text_start);
                let end = spec.end.min(text_end);
                (start < end).then(|| TextRunSpec {
                    start: start - text_start,
                    end: end - text_start,
                    ..spec.clone()
                })
            })
            .collect();
        let height = column
            .lines
            .iter()
            .map(|line| line.y + line.height)
            .fold(0.0f32, f32::max);
        column.rect = Rect::new(
            first.rect.x + index as f32 * (column_width + gap),
            first.rect.y,
            column_width,
            height,
        );
        columns.push(column);
    }
    if columns.len() < 2 {
        return false;
    }
    // The box is as tall as its tallest column, so the flow after it starts
    // where the columns end.
    layout.rect.height = columns
        .iter()
        .map(|column| column.rect.height)
        .fold(0.0f32, f32::max);
    layout.children = columns;
    true
}

/// Where each column starts and ends in the line list.
///
/// Lines are taken in order until the height they carry reaches its share of the
/// whole; every column keeps at least one line, and the last takes the rest. That
/// is the balancing rule a reader sees: two columns of near-equal height.
fn balance(lines: &[LineBox], count: usize) -> Vec<usize> {
    let total: f32 = lines.iter().map(|line| line.height).sum();
    let mut breaks = Vec::with_capacity(count + 1);
    breaks.push(0);
    let mut line = 0usize;
    let mut carried = 0.0f32;
    for column in 1..count {
        let want = total * column as f32 / count as f32;
        // Leave one line for each column that has not started.
        let limit = lines.len().saturating_sub(count - column);
        while line < limit {
            let height = lines[line].height;
            if carried + height > want {
                break;
            }
            carried += height;
            line += 1;
        }
        // An empty column would paint nothing; take one line instead.
        if line == *breaks.last().expect("a break") && line < lines.len() {
            carried += lines[line].height;
            line += 1;
        }
        breaks.push(line);
    }
    breaks.push(lines.len());
    breaks
}

/// `column-count`, or the count `column-width` implies for this box.
pub(crate) fn column_count(style: &ComputedStyle, available: f32, gap: f32) -> Option<u32> {
    if let Some(count) = count_value(style.get("column-count")) {
        // The cap is Chrome's: a page cannot ask for hundreds of columns and a
        // frame's worth of layout work in one box.
        return Some(count.clamp(1, 8));
    }
    let width = style
        .get("column-width")
        .map(|v| v.to_px(16.0, available))
        .filter(|w| w.is_finite() && *w > 1.0)?;
    let count = ((available + gap) / (width + gap)).floor();
    (count >= 1.0).then(|| (count as u32).clamp(1, 8))
}

fn count_value(value: Option<&swiftforge_css::Value>) -> Option<u32> {
    let number = match value? {
        swiftforge_css::Value::Number(n) => *n,
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    (number >= 1.0).then(|| number as u32)
}

/// `column-gap`, or one em, which is what a browser uses between columns.
pub(crate) fn column_gap(style: &ComputedStyle, font_size: f32, available: f32) -> f32 {
    style
        .get("column-gap")
        .or_else(|| style.get("gap"))
        .map(|value| value.to_px(font_size, available))
        .filter(|gap| gap.is_finite() && *gap >= 0.0)
        .unwrap_or(font_size)
}
