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
pub(super) fn rebreak(root: &mut LayoutBox, floats: &[Placed], ctx: Option<&Builder>) {
    let Some(ctx) = ctx else {
        return;
    };
    let right = root.rect.x + root.rect.width;
    rebreak_box(root, floats, ctx, root.rect.x, right);
}

fn rebreak_box(b: &mut LayoutBox, floats: &[Placed], ctx: &Builder, content_x: f32, content_right: f32) {
    if b.kind == BoxKind::Text {
        if b.text.trim().is_empty() {
            return;
        }
        // A left float pushes the whole block of text right; past it the lines
        // start at the same place, which is the one left edge the box keeps.
        let (x0, _) = usable(floats, b.rect.y, content_x, content_right);
        if x0 > b.rect.x {
            b.rect.x = x0;
        }
        let left = b.rect.x;
        let top = b.rect.y;
        b.rect.width = (content_right - left).max(0.0);
        let width_at = |line_top: f32| {
            let (start, end) = usable(floats, top + line_top, left, content_right);
            (end - start).max(1.0)
        };
        ctx.rebreak_text(b, &width_at);
        return;
    }
    for child in &mut b.children {
        rebreak_box(child, floats, ctx, content_x, content_right);
    }
    // The block holds what its children now reach: a narrower paragraph needs
    // more lines, and the block after it must start below them.
    b.rect.height = b.rect.height.max(children_bottom(b) - b.rect.y);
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
