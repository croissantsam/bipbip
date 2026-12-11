//! Composited layers over a flat display list.
//!
//! A layer is a contiguous range of paint ops that a compositor can move or
//! repaint as one unit without touching the rest of the frame. The list already
//! records those ranges while it is built — a `position: fixed` subtree, a
//! `position: sticky` box, a turned box — so this module only names them and
//! gives each one the rectangle it covers.
//!
//! Why it exists: a scroll changes the position of the content layer and
//! nothing else. A host that knows which range is anchored can shift the
//! content's pixels and repaint only the anchored ranges, instead of repainting
//! the whole frame because one header is pinned to the viewport
//! (`docs/performance/scroll-and-layers.md`).
//!
//! **What is not a layer yet.** An `opacity` group, a video frame and a canvas
//! element cross the list as ordinary paint ops in paint order; they are not
//! lifted into a range of their own. Nested `transform` is not composed either
//! (`docs/standards/css.md`).

use crate::{DisplayItem, Paint, Rect};

/// What makes a range of paint ops one layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// `position: fixed`: anchored to the viewport, so a scroll must not move
    /// its pixels.
    Fixed,
    /// `position: sticky`: follows the viewport by the scroll until its
    /// containing block pulls it away.
    Sticky,
    /// A turned box (`transform: rotate`): the ops paint whole, about one point.
    Turned,
}

/// A range of paint ops that paints as one unit, and the rect it covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub kind: LayerKind,
    /// First item of the layer in the display list.
    pub start: usize,
    /// One past its last item.
    pub end: usize,
    /// Union of the layer's paint bounds, in the list's own (CSS px) coordinates.
    /// An empty rect when the range holds no item.
    pub rect: Rect,
}

/// The bounds of one paint op, in CSS pixels.
pub fn item_rect(item: &DisplayItem) -> Rect {
    match &item.paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::BoxShadow { rect, .. }
        | Paint::BackdropBlur { rect, .. }
        | Paint::Image { rect, .. } => *rect,
        Paint::TextRun {
            x,
            baseline_y,
            font_size,
            text,
            ..
        } => Rect {
            x: *x,
            y: *baseline_y - font_size,
            width: font_size * text.chars().count() as f32,
            height: *font_size,
        },
    }
}

/// The union of a range's paint bounds. An empty range answers a zero rect at
/// the origin, which no scroll frame uses: every layer it reports holds an op.
pub(crate) fn range_rect(items: &[DisplayItem], start: usize, end: usize) -> Rect {
    let mut out: Option<Rect> = None;
    for item in items.get(start..end).unwrap_or(&[]) {
        let r = item_rect(item);
        out = Some(match out {
            None => r,
            Some(u) => {
                let x0 = u.x.min(r.x);
                let y0 = u.y.min(r.y);
                let x1 = (u.x + u.width).max(r.x + r.width);
                let y1 = (u.y + u.height).max(r.y + r.height);
                Rect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                }
            }
        });
    }
    out.unwrap_or(Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    })
}
