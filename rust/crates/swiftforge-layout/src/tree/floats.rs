//! Floats: a left or right box taken out of the block flow.
//!
//! A floated box leaves the vertical flow: it sits against one side of its
//! block's content box, at the height the flow had reached, and the boxes and
//! lines that follow it narrow beside it. This module holds that one rule
//! (`place`, `usable`, `rebreak`) so `position_children` stays readable.
//!
//! Two limits are deliberate. The float's own box is measured from the widest
//! line or child it already holds, because the build stage gave every child the
//! block's width; an auto-width float whose content fills the block therefore
//! takes the whole width. And a paragraph keeps one left edge for all its lines,
//! so a line under a left float starts at the float's right edge instead of
//! returning to the block's own left edge.

use super::*;

/// A float that has been placed, measured by its margin box in its block's
/// content coordinates.
pub(super) struct Placed {
    /// It took the left side; otherwise the right one.
    left: bool,
    /// The margin box, left and right.
    x0: f32,
    x1: f32,
    /// The margin box, top and bottom.
    top: f32,
    bottom: f32,
}

/// Place `b` as a float: shrunk to its content, against the side of a block
/// `width` wide whose content starts at `content_x`, with its margin-box top at
/// `top`. Answers the band it takes.
pub(super) fn place(b: &mut LayoutBox, width: f32, content_x: f32, top: f32) -> Placed {
    let edges = b.padding.horizontal() + b.border.horizontal() + b.margin.horizontal();
    b.rect.width = shrink_to_fit(b, (width - edges).max(0.0));
    let margin_w = b.rect.width + edges;
    let margin_left = if b.float == 1 {
        content_x
    } else {
        (content_x + width - margin_w).max(content_x)
    };
    b.rect.x = margin_left + b.margin.left + b.border.left;
    b.rect.y = top + b.margin.top + b.border.top;
    let margin_h = b.rect.height
        + b.padding.vertical()
        + b.border.vertical()
        + b.margin.vertical();
    Placed {
        left: b.float == 1,
        x0: margin_left,
        x1: margin_left + margin_w,
        top,
        bottom: top + margin_h,
    }
}

/// The width a floated box takes: the one it was authored with, or the widest
/// line or child it holds, never more than the room it has.
fn shrink_to_fit(b: &LayoutBox, room: f32) -> f32 {
    if b.rect.width > 0.0 && b.rect.width <= room {
        return b.rect.width;
    }
    let mut widest = b.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
    for child in &b.children {
        let w = child.rect.width + child.padding.horizontal() + child.border.horizontal();
        widest = widest.max(w);
    }
    if widest <= 0.0 {
        widest = room;
    }
    widest.min(room).max(0.0)
}

/// The horizontal room a box whose top is at `top` may use beside `floats`: the
/// block's content box narrowed by every float that band meets.
pub(super) fn usable(floats: &[Placed], top: f32, content_x: f32, content_right: f32) -> (f32, f32) {
    let mut x0 = content_x;
    let mut x1 = content_right;
    for float in floats {
        if top >= float.bottom || top < float.top {
            continue;
        }
        if float.left {
            x0 = x0.max(float.x1);
        } else {
            x1 = x1.min(float.x0);
        }
    }
    (x0, x1.max(x0))
}

/// Re-break the text `root` holds where the floats take part of each line's
/// room, then grow the blocks that need more lines for it.
pub(super) fn rebreak(
    root: &mut LayoutBox,
    floats: &[Placed],
    ctx: Option<&Builder>,
    content_x: f32,
    content_right: f32,
) {
    let Some(ctx) = ctx else {
        return;
    };
    rebreak_box(root, floats, ctx, content_x, content_right);
}

fn rebreak_box(b: &mut LayoutBox, floats: &[Placed], ctx: &Builder, content_x: f32, content_right: f32) {
    if b.kind == BoxKind::Text {
        return;
    }
    // A text box can be split where the room changes side, so the boxes that
    // follow it go into the same child list, after the stretch they carry.
    let mut extra: Vec<(usize, Vec<LayoutBox>)> = Vec::new();
    for (index, child) in b.children.iter_mut().enumerate() {
        if child.kind == BoxKind::Text {
            let rest = rebreak_text_box(child, floats, ctx, content_x, content_right);
            if !rest.is_empty() {
                extra.push((index + 1, rest));
            }
        } else {
            rebreak_box(child, floats, ctx, content_x, content_right);
        }
    }
    // Insert back to front, so an earlier insertion keeps the later index
    // pointing at the right place.
    for (at, boxes) in extra.into_iter().rev() {
        for (offset, box_) in boxes.into_iter().enumerate() {
            b.children.insert(at + offset, box_);
        }
    }
    // The block holds what its children now reach: a narrower paragraph needs
    // more lines, and the block after it must start below them.
    b.rect.height = b.rect.height.max(children_bottom(b) - b.rect.y);
}

/// Re-break one text box around the floats. The stretch of lines with one left
/// edge stays in `b`; every later stretch comes back as its own text box, with
/// its own left edge, for the caller to place after it.
///
/// A line under a left float starts at the block's own left edge, so the text
/// above it and the text beside it cannot share one box: each box has one `x`.
fn rebreak_text_box(
    b: &mut LayoutBox,
    floats: &[Placed],
    ctx: &Builder,
    content_x: f32,
    content_right: f32,
) -> Vec<LayoutBox> {
    if b.text.trim().is_empty() || floats.is_empty() {
        return Vec::new();
    }
    let top = b.rect.y;
    let width_at = |line_top: f32| {
        let (start, end) = usable(floats, top + line_top, content_x, content_right);
        (end - start).max(1.0)
    };
    ctx.rebreak_text(b, &width_at);
    if b.lines.is_empty() {
        return Vec::new();
    }
    // Each line's left edge, from the floats it meets.
    let lefts: Vec<f32> = b
        .lines
        .iter()
        .map(|line| usable(floats, top + line.y, content_x, content_right).0)
        .collect();
    let first_left = lefts[0];
    let split = lefts
        .iter()
        .position(|left| (left - first_left).abs() > 0.5)
        .unwrap_or(lefts.len());
    // One stretch: the box keeps every line and moves under its first float.
    let template = b.clone();
    if split == lefts.len() {
        b.rect.x = first_left;
        b.rect.width = (content_right - first_left).max(0.0);
        b.rect.height = b.lines.iter().map(|line| line.height).sum();
        return Vec::new();
    }
    // Several stretches: the first stays, the rest become boxes of their own.
    let mut rest: Vec<LayoutBox> = Vec::new();
    let mut at = split;
    while at < lefts.len() {
        let left = lefts[at];
        let end = lefts[at..]
            .iter()
            .position(|other| (other - left).abs() > 0.5)
            .map(|count| at + count)
            .unwrap_or(lefts.len());
        let lines: Vec<LineBox> = b.lines[at..end].to_vec();
        let shift = lines[0].y;
        let height: f32 = lines.iter().map(|line| line.height).sum();
        let mut box_ = template.clone();
        box_.rect = crate::Rect::new(
            left,
            top + shift,
            (content_right - left).max(0.0),
            height,
        );
        box_.lines = lines
            .into_iter()
            .map(|mut line| {
                line.y -= shift;
                line
            })
            .collect();
        rest.push(box_);
        at = end;
    }
    b.lines.truncate(split);
    b.rect.x = first_left;
    b.rect.width = (content_right - first_left).max(0.0);
    b.rect.height = b.lines.iter().map(|line| line.height).sum();
    rest
}

/// The lowest edge any descendant of `b` reaches, in absolute coordinates.
fn children_bottom(b: &LayoutBox) -> f32 {
    let mut bottom = b.rect.y;
    for child in &b.children {
        let rect = child.border_rect();
        bottom = bottom.max(rect.y + rect.height);
        bottom = bottom.max(children_bottom(child));
    }
    bottom
}
