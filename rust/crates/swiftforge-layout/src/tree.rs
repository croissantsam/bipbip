//! Layout tree construction: DOM + computed styles -> layout boxes.

use std::collections::{HashMap, HashSet};

use swiftforge_css::{ComputedStyle, Value};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_text::{PlatformShaper, Shaper};

use crate::layout_box::{
    BoxKind, GridTrack, LayoutBox, LineBox, Origin, Spacing, TextPiece, TextRunSpec,
};

/// Lay out `doc` with the given computed styles into a forest of layout boxes
/// (one root block for the document). `viewport_width` is the initial containing
/// block width.
///
/// No viewport height is known here, so a `position: fixed` box anchored only
/// by `bottom` is placed against the laid-out document height — never against
/// the width, which would put it past the bottom of a tall document and short
/// of it on a narrow one. Callers that know the viewport height should use
/// [`layout_document_in_viewport`].
pub fn layout_document(
    doc: &Document,
    styles: &HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
) -> LayoutBox {
    layout_with_viewport(doc, styles, viewport_width, None)
}

/// Lay `doc` out against a viewport of `viewport_width` x `viewport_height`.
/// `position: fixed` boxes anchor to that viewport, so a page that knows its
/// height (the interactive page does) resolves their `bottom` offsets too.
pub fn layout_document_in_viewport(
    doc: &Document,
    styles: &HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
    viewport_height: f32,
) -> LayoutBox {
    layout_with_viewport(doc, styles, viewport_width, Some(viewport_height))
}

/// Move a box by its `transform` translate, including the `%` part: a CSS
/// percentage there is a share of the box's own border box, so it can only be
/// resolved once the box is sized. The box keeps its layout slot either way.
fn apply_translate_offsets(child: &mut LayoutBox) {
    let border_w = child.rect.width + child.padding.horizontal() + child.border.horizontal();
    let border_h = child.rect.height + child.padding.vertical() + child.border.vertical();
    child.rect.x += child.tx + child.tx_pct * border_w;
    child.rect.y += child.ty + child.ty_pct * border_h;
}

fn layout_with_viewport(
    doc: &Document,
    styles: &HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
    viewport_height: Option<f32>,
) -> LayoutBox {
    let shaper = PlatformShaper::default();
    let mut builder = Builder {
        doc,
        styles,
        shaper: &shaper,
        intrinsic_done: HashSet::new(),
    };
    let root = doc.root();

    // The document root behaves as a block spanning the viewport.
    let mut root_box = builder.build_box(root, viewport_width, 0.0, viewport_width, Measure::Line);
    root_box.kind = BoxKind::Block;
    root_box.rect.x = 0.0;
    root_box.rect.y = 0.0;
    if root_box.rect.width <= 0.0 {
        root_box.rect.width = viewport_width;
    }
    // The root is the initial containing block: a percentage `top`/`bottom` of
    // an absolutely positioned box with no positioned ancestor is a share of the
    // viewport height.
    let initial_cb_height = viewport_height.unwrap_or(root_box.rect.height.max(0.0));
    position_children_with(&mut root_box, 0.0, 0.0, initial_cb_height, Some(&builder));
    // A fixed box anchored by `bottom` needs a bottom edge. Without a viewport
    // height, the document's own laid-out height is the only honest one.
    let bottom_edge = viewport_height.unwrap_or_else(|| root_box.rect.height.max(0.0));
    position_fixed_boxes(&mut root_box, viewport_width, bottom_edge);
    root_box
}

/// Move every `position: fixed` box (and the subtree it carries) onto the
/// viewport: `top`/`left` measure from the viewport's top-left corner,
/// `right`/`bottom` from its far edges, never from the containing block. The
/// subtree moves with the box, so its normal-flow descendants keep their place
/// relative to it, and a fixed box nested in another is re-anchored too.
fn position_fixed_boxes(plant: &mut LayoutBox, viewport_width: f32, viewport_height: f32) {
    for child in &mut plant.children {
        if child.fixed {
            let top = absolute_content_top(child, viewport_height);
            let left = absolute_content_left(child, viewport_width);
            let dx = left.map(|x| x - child.rect.x).unwrap_or(0.0);
            let dy = top.map(|y| y - child.rect.y).unwrap_or(0.0);
            shift_subtree(child, dx, dy);
            // A fixed box inside this one is anchored to the viewport as well,
            // against its already-shifted position.
            position_fixed_boxes(child, viewport_width, viewport_height);
        } else {
            position_fixed_boxes(child, viewport_width, viewport_height);
        }
    }
}

fn shift_subtree(plant: &mut LayoutBox, dx: f32, dy: f32) {
    plant.rect.x += dx;
    plant.rect.y += dy;
    for child in &mut plant.children {
        shift_subtree(child, dx, dy);
    }
}

/// A `top` offset in px: a length when one was given, otherwise a percentage of
/// the containing block's height. `None` when the property is absent.
fn offset_from_top(b: &LayoutBox, height: f32) -> Option<f32> {
    if !b.off_top.is_nan() {
        Some(b.off_top)
    } else if !b.off_top_pct.is_nan() {
        Some(b.off_top_pct * height)
    } else {
        None
    }
}

/// A `bottom` offset in px, as a percentage of the containing block's height
/// when it was written that way. `None` when the property is absent.
fn offset_from_bottom(b: &LayoutBox, height: f32) -> Option<f32> {
    if !b.off_bottom.is_nan() {
        Some(b.off_bottom)
    } else if !b.off_bottom_pct.is_nan() {
        Some(b.off_bottom_pct * height)
    } else {
        None
    }
}

/// The content-box top of an absolutely positioned box, measured from the
/// containing block's top edge. `top`/`bottom` place the box's *margin* edge, so
/// its margin, border and padding are added on the way in — a negative margin
/// pulls the box back, which is how a card centres itself. `None` when neither
/// offset is written.
fn absolute_content_top(b: &LayoutBox, height: f32) -> Option<f32> {
    let inset = b.margin.top + b.border.top + b.padding.top;
    if let Some(top) = offset_from_top(b, height) {
        return Some(top + inset);
    }
    let bottom = offset_from_bottom(b, height)?;
    let border_box = b.rect.height + b.padding.vertical() + b.border.vertical();
    Some((height - bottom - b.margin.bottom - border_box).max(0.0) + inset)
}

/// The content-box left of an absolutely positioned box, measured from the
/// containing block's left edge, with the same margin/border/padding rule as
/// [`absolute_content_top`]. `None` when neither `left` nor `right` is written.
fn absolute_content_left(b: &LayoutBox, width: f32) -> Option<f32> {
    let inset = b.margin.left + b.border.left + b.padding.left;
    if !b.off_left.is_nan() {
        return Some(b.off_left + inset);
    }
    if b.off_right.is_nan() {
        return None;
    }
    let border_box = b.rect.width + b.padding.horizontal() + b.border.horizontal();
    Some((width - b.off_right - b.margin.right - border_box).max(0.0) + inset)
}

/// Two adjoining vertical margins collapse into a single gap: the largest
/// positive margin plus the most negative one. They never add, so two stacked
/// paragraphs keep one line of space, and a negative margin pulls the next box
/// up by however much it is larger than the positive side.
pub(crate) fn collapse_vertical_margins(a: f32, b: f32) -> f32 {
    a.max(0.0).max(b.max(0.0)) + a.min(0.0).min(b.min(0.0))
}

/// Assign absolute coordinates to a box's children given the box's content
/// origin. Children stack vertically (block flow) with margins/padding/border.
///
/// No shaper is available here, so a box laid out through this entry point
/// (a grid item, a fixed box) keeps the lines it was built with: floats narrow
/// text only where the builder is still alive (`position_children_with`).
fn position_children(plant: &mut LayoutBox, content_x: f32, content_y: f32, cb_height: f32) {
    position_children_with(plant, content_x, content_y, cb_height, None)
}

/// The same pass, with the builder the floats need to re-break text.
fn position_children_with(
    plant: &mut LayoutBox,
    content_x: f32,
    content_y: f32,
    cb_height: f32,
    ctx: Option<&Builder>,
) {
    // The containing block for this box's absolutely positioned children: the
    // box itself when it is positioned, otherwise whatever contains it.
    // `top`/`left` are measured from its **padding box** (one padding inward
    // from the content origin), and a percentage `top`/`bottom` is a share of its
    // height.
    let positioned = plant.position != 0;
    let cb_x = if positioned {
        content_x - plant.padding.left
    } else {
        content_x
    };
    let cb_y = if positioned {
        content_y - plant.padding.top
    } else {
        content_y
    };
    let cb_width = if positioned {
        plant.rect.width + plant.padding.horizontal()
    } else {
        plant.rect.width
    };
    let child_cb_height = if positioned {
        plant.rect.height + plant.padding.vertical()
    } else {
        cb_height
    };
    if plant.kind == BoxKind::Grid {
        position_grid(plant, content_x, content_y, child_cb_height);
        return;
    }
    if plant.kind == BoxKind::Table {
        position_table(plant, content_x, content_y, child_cb_height);
        return;
    }
    if plant.kind == BoxKind::Flex {
        position_flex(plant, content_x, content_y, child_cb_height);
        // handle absolute children inside flex
        for child in &mut plant.children {
            if child.position == 2 || child.position == 3 {
                let top = absolute_content_top(child, child_cb_height).unwrap_or(0.0);
                let left = absolute_content_left(child, cb_width).unwrap_or(0.0);
                child.rect.x = cb_x + left;
                child.rect.y = cb_y + top;
                let cx = child.rect.x;
                let cy = child.rect.y;
                position_children_with(child, cx, cy, child_cb_height, ctx);
                apply_translate_offsets(child);
                child.rect.width *= child.sx;
                child.rect.height *= child.sy;
            }
        }
        return;
    }
    let mut y = content_y;
    // Bottom margin of the previous in-flow child, so the next child's top
    // margin collapses with it instead of adding to it. An out-of-flow box
    // breaks nothing: it is skipped and leaves the pending margin in place.
    let mut prev_bottom: Option<f32> = None;
    // The floats placed so far in this block's flow, in its content coordinates.
    let mut floats: Vec<floats::Placed> = Vec::new();
    for child in &mut plant.children {
        if child.position == 2 || child.position == 3 {
            // absolute/fixed: remove from flow
            let top = absolute_content_top(child, child_cb_height).unwrap_or(0.0);
            let left = absolute_content_left(child, cb_width).unwrap_or(0.0);
            child.rect.x = cb_x + left;
            child.rect.y = cb_y + top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children_with(child, cx, cy, child_cb_height, ctx);
            // An out-of-flow box carries its own transform too; without this an
            // absolutely positioned `translate(-50%,-50%)` box stays in the
            // bottom-right quadrant (Speedometer's test frame did).
            apply_translate_offsets(child);
            child.rect.width *= child.sx;
            child.rect.height *= child.sy;
            continue;
        }
        let top_margin = match prev_bottom {
            Some(bottom) => collapse_vertical_margins(bottom, child.margin.top),
            None => child.margin.top,
        };
        // A float leaves the block flow: it takes a side at the height the flow
        // has reached, and what follows narrows beside it.
        if child.float != 0 {
            let placed = floats::place(child, plant.rect.width, content_x, y + top_margin);
            let (cx, cy) = (child.rect.x, child.rect.y);
            position_children_with(child, cx, cy, child_cb_height, ctx);
            // It was built at the room it had; its own text now wraps for the
            // width it kept.
            floats::rebreak(
                child,
                &[],
                ctx,
                child.rect.x,
                child.rect.x + child.rect.width,
            );
            apply_translate_offsets(child);
            floats.push(placed);
            continue;
        }
        let child_top = y + top_margin;
        // The room this child has once the floats beside it are taken out.
        let (band_x0, band_x1) = floats::usable(
            &floats,
            child_top + child.margin.top + child.border.top + child.padding.top,
            content_x,
            content_x + plant.rect.width,
        );
        let child_x = if child.margin_auto_left && child.margin_auto_right {
            let avail = plant.rect.width - (child.rect.width + child.padding.horizontal() + child.border.horizontal());
            content_x + (avail / 2.0).max(0.0) + child.padding.left + child.border.left
        } else if child.margin_auto_left {
            let avail = plant.rect.width - (child.rect.width + child.padding.horizontal() + child.border.horizontal() + child.margin.right);
            content_x + avail.max(0.0) + child.padding.left + child.border.left
        } else if child.margin_auto_right {
            content_x + child.margin.left + child.padding.left + child.border.left
        } else {
            band_x0 + child.margin.left + child.padding.left + child.border.left
        };
        // Beside a float the box is narrower: the room left after its own edges.
        if !floats.is_empty() {
            let room = (band_x1 - band_x0
                - child.margin.horizontal()
                - child.padding.horizontal()
                - child.border.horizontal())
                .max(0.0);
            if room < child.rect.width {
                child.rect.width = room;
            }
        }
        child.rect.x = child_x;
        child.rect.y = child_top + child.padding.top + child.border.top;
        let child_content_x = child.rect.x;
        let child_content_y = child.rect.y;
        position_children_with(child, child_content_x, child_content_y, child_cb_height, ctx);
        // The text it holds re-breaks line by line around the floats, and the
        // block grows when the narrower lines need more of them. The room the
        // floats measure against is this block's own content box, not the
        // narrowed one the child got.
        if !floats.is_empty() {
            floats::rebreak(
                child,
                &floats,
                ctx,
                content_x,
                content_x + plant.rect.width,
            );
        }
        // transform (translate/scale) applies to the rendered box. A `%`
        // translate is a share of the box's own border box, known only here.
        apply_translate_offsets(child);
        child.rect.width *= child.sx;
        child.rect.height *= child.sy;
        // A relative offset moves the box from where it was laid out. A sticky
        // box is *painted* away from that spot as the page scrolls (the display
        // list does that), so in layout it stays exactly where the flow put it and
        // the rest of the flow is not disturbed.
        if child.position == 1 {
            // A relative box moves from where the flow put it; a percentage
            // `top` is a share of the containing block's height, as above.
            if let Some(dy) = offset_from_top(child, plant.rect.height) {
                child.rect.y += dy;
            }
            if !child.off_left.is_nan() { child.rect.x += child.off_left; }
        }
        y += top_margin
            + child.border.top
            + child.padding.top
            + child.rect.height
            + child.padding.bottom
            + child.border.bottom;
        prev_bottom = Some(child.margin.bottom);
    }
    // A box that asked for columns is fragmented here, after its children are in
    // absolute coordinates and before the parent adds its height to the flow, so
    // the block after it starts where the columns end (see `tree/columns.rs`).
    columns::fragment(plant);
}

/// Position table rows and their cells. The table builder already placed every
/// row and cell relative to the table's content origin (it is the only place
/// that knows the column widths and row heights, spans included), so this pass
/// only moves them into absolute coordinates and lays out what each cell holds.
fn position_table(plant: &mut LayoutBox, content_x: f32, content_y: f32, cb_height: f32) {
    let child_cb_height = if plant.position != 0 {
        plant.rect.height
    } else {
        cb_height
    };
    for row in &mut plant.children {
        row.rect.x += content_x;
        row.rect.y += content_y;
        for cell in &mut row.children {
            cell.rect.x += content_x;
            cell.rect.y += content_y;
            let cx = cell.rect.x;
            let cy = cell.rect.y;
            position_children(cell, cx, cy, child_cb_height);
        }
    }
}

/// Position flex children along the main axis (row or column).
fn position_flex(plant: &mut LayoutBox, content_x: f32, content_y: f32, cb_height: f32) {
    let child_cb_height = if plant.position != 0 {
        plant.rect.height
    } else {
        cb_height
    };
    let column = plant.flex_column;
    let _ = plant.flex_wrap;
    let gap = plant.gap;
    // Lines are spaced by the cross-axis gap, which is the other longhand.
    let cross_gap = plant.cross_gap;
    let jc = plant.justify_content;
    let ai = plant.align_items;
    let n = plant.children.len();
    if n == 0 {
        return;
    }

    // Column layout (no wrap for now).
    if column {
        // The main axis is the height, so free space comes from the container's
        // height (an explicit `height` or a `min-height`), never from its width.
        // A column container sized to its items has none, so it packs from the
        // top exactly as before.
        let used: f32 = plant
            .children
            .iter()
            .map(|c| {
                c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical()
            })
            .sum::<f32>()
            + gap * n.saturating_sub(1) as f32;
        let free = (plant.rect.height - used).max(0.0);
        let (mut offset, extra_gap) = match jc {
            1 => (free / 2.0, 0.0),
            2 => (free, 0.0),
            3 if n > 1 => (0.0, free / (n as f32 - 1.0)),
            4 => {
                let share = free / n as f32;
                (share / 2.0, share)
            }
            5 => {
                let share = free / (n as f32 + 1.0);
                (share, share)
            }
            _ => (0.0, 0.0),
        };
        for (i, child) in plant.children.iter_mut().enumerate() {
            // `align-self` overrides the container's `align-items` for this item.
            let align = child.align_self.unwrap_or(ai);
            // Default align-items:stretch — a column flex item fills the cross
            // (width) axis (the pct_basis-derived explicit width already set on
            // the box is preserved by taking the max).
            if align == 0 {
                // Its own min-width/max-width still bound what it can fill.
                let stretched = (plant.rect.width - child.margin.horizontal() - child.padding.horizontal() - child.border.horizontal())
                    .max(0.0)
                    .min(child.max_width)
                    .max(child.min_width);
                if stretched > child.rect.width {
                    child.rect.width = stretched;
                }
            }
            let cross_free = (plant.rect.width - (child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal())).max(0.0);
            let cross_offset = match align {
                1 => 0.0,
                2 => cross_free / 2.0,
                3 => cross_free,
                _ => 0.0,
            };
            child.rect.x = content_x + cross_offset + child.margin.left + child.padding.left + child.border.left;
            child.rect.y = content_y + offset + child.margin.top + child.padding.top + child.border.top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy, child_cb_height);
            apply_translate_offsets(child);
            child.rect.width *= child.sx;
                child.rect.height *= child.sy;
            offset += child.margin.top + child.border.top + child.padding.top
                + child.rect.height + child.padding.bottom + child.border.bottom + child.margin.bottom;
            if i + 1 < n { offset += gap + extra_gap; }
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
        // Wrap onto a new line when the item would overflow the container — only
        // when the author asked for it (`flex-wrap: wrap`). An intrinsic container
        // has no definite width and therefore never wraps.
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

    // `align-content`: a wrapping container that is taller than its lines shares
    // the extra cross-axis space between them — centred, pushed to the end, or
    // spread out. `stretch` has nothing to give (the build sized the container to
    // its lines), so it packs from the top like `flex-start`.
    let line_heights: Vec<f32> = lines
        .iter()
        .map(|line| {
            line.iter().fold(0.0f32, |height, &idx| {
                let c = &plant.children[idx];
                height.max(
                    c.rect.height + c.margin.vertical() + c.padding.vertical() + c.border.vertical(),
                )
            })
        })
        .collect();
    let lines_used: f32 =
        line_heights.iter().sum::<f32>() + cross_gap * lines.len().saturating_sub(1) as f32;
    let free_cross = (plant.rect.height - lines_used).max(0.0);
    let (line_offset, line_extra_gap) = if !plant.flex_wrap || lines.len() < 2 || free_cross <= 0.0 {
        (0.0, 0.0)
    } else {
        match plant.align_content {
            1 => (free_cross / 2.0, 0.0),
            2 => (free_cross, 0.0),
            3 => (0.0, free_cross / (lines.len() as f32 - 1.0)),
            4 => {
                let share = free_cross / lines.len() as f32;
                (share / 2.0, share)
            }
            5 => {
                let share = free_cross / (lines.len() as f32 + 1.0);
                (share, share)
            }
            _ => (0.0, 0.0),
        }
    };

    // Position each line.
    let mut y_offset = line_offset;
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
                        // flex-shrink stops at the item's min-width.
                        let floor = plant.children[idx].min_width;
                        plant.children[idx].rect.width = w.max(0.0).max(floor);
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
                        // Growing respects the item's own max-width/min-width.
                        let child = &mut plant.children[idx];
                        let grown = child.rect.width + free * (g / total_grow);
                        child.rect.width = grown.min(child.max_width).max(child.min_width);
                    }
                }
                grew = true;
            }
        }
        // Auto margins on flex items absorb free space (e.g. `margin-left:auto`
        // pushes an item to the right). They take precedence over justify-content
        // and every auto margin on the line takes an equal share, so
        // `margin-left:auto; margin-right:auto` centres an item instead of
        // pushing it all the way right, and several auto margins share the space.
        let auto_count: u32 = line
            .iter()
            .map(|&idx| {
                let c = &plant.children[idx];
                c.margin_auto_left as u32 + c.margin_auto_right as u32
            })
            .sum();
        let has_auto = auto_count > 0;
        let free = if grew { 0.0 } else { free };
        let auto_share = if has_auto { free / auto_count as f32 } else { 0.0 };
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
                offset += auto_share;
            }
            // `align-items: stretch` (the default) fills the line's height: an
            // item shorter than its line grows to it, so rows of cards and columns
            // of a toolbar line up. A taller item keeps its own size, and
            // `align-self` can send one item back to its own height.
            let align = child.align_self.unwrap_or(ai);
            if align == 0 {
                // Its own min-height/max-height still bound what it can fill.
                let filled = (line_height
                    - child.margin.vertical()
                    - child.padding.vertical()
                    - child.border.vertical())
                    .max(0.0)
                    .min(child.max_height)
                    .max(child.min_height);
                if filled > child.rect.height {
                    child.rect.height = filled;
                }
            }
            let cross_free = (line_height - (child.rect.height + child.margin.vertical() + child.padding.vertical() + child.border.vertical())).max(0.0);
            let cross_offset = match align {
                1 => 0.0,
                2 => cross_free / 2.0,
                3 => cross_free,
                _ => 0.0,
            };
            child.rect.x = content_x + offset + child.margin.left + child.padding.left + child.border.left;
            child.rect.y = content_y + y_offset + cross_offset + child.margin.top + child.padding.top + child.border.top;
            let cx = child.rect.x;
            let cy = child.rect.y;
            position_children(child, cx, cy, child_cb_height);
            let w = child.rect.width + child.margin.horizontal() + child.padding.horizontal() + child.border.horizontal();
            offset += w;
            if child.margin_auto_right {
                offset += auto_share;
            }
            if j + 1 < line_count {
                offset += gap + extra_gap;
            }
        }
        y_offset += line_height + cross_gap + line_extra_gap;
    }
    // The container grows to hold the lines it made. `y_offset` carries a gap
    // (and, when lines were spread out, another one) after the last line, which
    // the height must not count.
    if lines.len() > 1 {
        plant.rect.height = plant.rect.height.max(y_offset - cross_gap - line_extra_gap);
    }
    // `min-height`/`max-height` bound the container too, whichever way its height
    // was arrived at.
    plant.rect.height = plant.rect.height.min(plant.max_height).max(plant.min_height);
}

/// What a box's width is measured from.
///
/// `Line` is an ordinary layout: the box is as wide as its containing block
/// gives it, and a zero width there still means "no width available", which
/// lays the content out unwrapped (a flex item measured at 0). `MinContent` is
/// the explicit measuring pass behind `width: min-content`: the content is
/// broken at every word, so its widest line is its widest unbreakable piece.
/// `max-content` needs no mode of its own — a box measured at a zero width
/// already lays out unwrapped.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Measure {
    Line,
    MinContent,
}

/// The width a run of text is broken at under `measure`.
pub(crate) fn measure_width(measure: Measure, width: f32) -> f32 {
    match measure {
        Measure::MinContent => 0.0,
        Measure::Line if width <= 0.0 => f32::MAX,
        Measure::Line => width,
    }
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a HashMap<NodeId, ComputedStyle>,
    shaper: &'a dyn Shaper,
    /// Nodes whose `min-content`/`max-content`/`fit-content` width is being
    /// laid out at the measured size: the measuring pass re-enters the same
    /// node, and without this it would measure itself again for ever.
    intrinsic_done: HashSet<NodeId>,
}

mod builder;
mod columns;
mod flex;
mod floats;
mod inline;
mod logical;
mod values;

/// The colour a style paints as its background (`background-color`, or the
/// colour layer of the `background` shorthand), when it has one.
pub fn background_color(style: &swiftforge_css::ComputedStyle) -> Option<(u8, u8, u8, f32)> {
    values::resolve_background(style)
}
mod grid;
mod table;
mod text_transform;

pub(crate) use values::*;
pub(crate) use text_transform::TextTransform;
pub(crate) use grid::*;
