//! Layout tree construction: DOM + computed styles -> layout boxes.

use std::collections::HashMap;

use swiftforge_css::{ComputedStyle, Value};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_text::{PlatformShaper, Shaper};

use crate::layout_box::{BoxKind, LayoutBox, LineBox, Spacing, TextPiece, TextRunSpec};

/// Lay out `doc` with the given computed styles into a forest of layout boxes
/// (one root block for the document). `viewport_width` is the initial containing
/// block width.
pub fn layout_document(
    doc: &Document,
    styles: &HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
) -> LayoutBox {
    let shaper = PlatformShaper::default();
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
    if plant.kind == BoxKind::Table {
        position_table(plant, content_x, content_y);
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

/// Position table rows and their cells: cells sit side by side along a row, and
/// rows stack by their height. A cell's box was sized (and stretched to its
/// row's height) when the table was built.
fn position_table(plant: &mut LayoutBox, content_x: f32, content_y: f32) {
    let mut y = content_y;
    for row in &mut plant.children {
        let mut x = content_x;
        let mut row_height = 0.0f32;
        for cell in &mut row.children {
            cell.rect.x = x + cell.margin.left + cell.border.left + cell.padding.left;
            cell.rect.y = y + cell.margin.top + cell.border.top + cell.padding.top;
            let cx = cell.rect.x;
            let cy = cell.rect.y;
            position_children(cell, cx, cy);
            row_height = row_height.max(
                cell.margin.vertical()
                    + cell.border.vertical()
                    + cell.padding.vertical()
                    + cell.rect.height,
            );
            x += cell.margin.horizontal()
                + cell.border.horizontal()
                + cell.padding.horizontal()
                + cell.rect.width;
        }
        row.rect.x = content_x;
        row.rect.y = y;
        row.rect.width = plant.rect.width;
        row.rect.height = row_height;
        y += row_height;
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

mod builder;
mod flex;
mod inline;
mod values;
mod grid;
mod table;

pub(crate) use values::*;
pub(crate) use grid::*;
