//! Scroll containers on a live page: `overflow: auto`/`scroll` boxes that
//! scroll their own content while the document stays where it is.
//!
//! The layout stage records the container and the extent its content overflows
//! by (`LayoutBox::is_scroll_container`, `LayoutBox::scroll_extent`); this
//! module is the page half. Two rules keep it one model instead of two:
//!
//! - **The offset lives on the page, not in the layout tree.** `layout` keeps
//!   the unscrolled geometry, so the extent and the next scroll are always
//!   measured from the same place. A frame paints a copy with the offsets
//!   applied (`apply_scroll_offsets`), and that copy is also what a hit test
//!   reads, so a click lands on the box the user sees.
//! - **A container scroll re-renders.** Applying an offset moves and clips a
//!   subtree, which the display list's document-scroll translation cannot
//!   express; the document's own scroll keeps its cached-list fast path
//!   (`InteractivePage::redraw`). A container scroll is rare next to a wheel
//!   event on the page, and this path is correct before it is fast.

use std::collections::HashMap;

use swiftforge_dom::NodeId;
use swiftforge_layout::LayoutBox;

use crate::interactive::InteractivePage;

/// Deepest layout box containing the point (document coordinates); later boxes
/// win at the same depth, matching DOM paint order.
///
/// `clip` is the area the nearest clipping ancestor paints its content into. A
/// point outside it cannot touch that content, however far the content's own
/// box reaches: a child overflowing an `overflow: hidden` or `overflow: auto`
/// box paints nothing outside it, so it must not take a click there either — a
/// link placed below such a box would otherwise be unhittable, because the
/// overflowing child's box covers the point at a greater depth.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hit_test<'a>(
    b: &'a LayoutBox,
    x: f32,
    y: f32,
    scroll_y: f32,
    depth: usize,
    in_fixed: bool,
    clip: Option<swiftforge_layout::Rect>,
    best: &mut Option<(usize, bool, NodeId)>,
) {
    if b.hidden {
        return;
    }
    // A fixed box (and everything it carries) already sits in viewport
    // coordinates, so the pointer's document offset must not be added to it.
    let in_fixed = in_fixed || b.fixed;
    let point_y = if in_fixed { y } else { y + scroll_y };
    let inside = |rect: swiftforge_layout::Rect| {
        x >= rect.x
            && x <= rect.x + rect.width
            && point_y >= rect.y
            && point_y <= rect.y + rect.height
    };
    // Boxes for text runs carry node 0 (they own no DOM element), so they are
    // never the hit — the click belongs to the nearest element box around them
    // — but their children (none) would still be visited.
    if b.node.0 != 0 {
        let r = b.border_rect();
        let unclipped = clip.is_none_or(|c| inside(c));
        if r.width > 0.0 && r.height > 0.0 && inside(r) && unclipped {
            // The deepest box wins; at equal depth the later box wins, except
            // that a fixed box paints above the document flow and so keeps the
            // hit over a scrolled box that happens to cover the same point.
            match best {
                Some((d, fixed, _)) if *d > depth || (*d == depth && *fixed && !in_fixed) => {}
                _ => *best = Some((depth, in_fixed, b.node)),
            }
        }
    }
    // A box that clips its content clips the hit test too, for its descendants
    // and not for itself: its own background paints outside its clip.
    let child_clip = if b.overflow != 0 && !b.hidden {
        let pb = b.padding_rect();
        Some(match clip {
            None => pb,
            Some(c) => swiftforge_layout::Rect {
                x: c.x.max(pb.x),
                y: c.y.max(pb.y),
                width: (c.x + c.width).min(pb.x + pb.width) - c.x.max(pb.x),
                height: (c.y + c.height).min(pb.y + pb.height) - c.y.max(pb.y),
            },
        })
    } else {
        clip
    };
    for c in &b.children {
        hit_test(c, x, y, scroll_y, depth + 1, in_fixed, child_clip, best);
    }
}

impl InteractivePage {
    /// Scroll the innermost scroll container under a viewport point by `(dx,
    /// dy)` CSS pixels, and answer whether a container took the scroll.
    ///
    /// `dy` is positive for a wheel turned down: the content moves up, as in a
    /// browser. The offset stops at the container's own extent, so a box with
    /// nothing to scroll answers `false` and keeps no offset.
    pub fn scroll_container_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        // Layout coordinates are document coordinates; the point arrives in the
        // viewport, so the document's scroll offset is added once.
        let point_y = y + self.scroll_y();
        let target = {
            let Some(root) = self.layout.as_ref() else {
                return false;
            };
            let Some(node) = deepest_scroll_container(root, x, point_y) else {
                return false;
            };
            let Some(b) = find_node(root, node) else {
                return false;
            };
            (node, b.scroll_extent(), snap_points(b))
        };
        let (node, extent, snap) = target;
        let (sx, sy) = self.scroll_offset(node);
        let mut next_x = (sx + dx).clamp(0.0, extent.0);
        let mut next_y = (sy + dy).clamp(0.0, extent.1);
        // `scroll-snap-type`: an axis that snaps stops on the nearest snap
        // point instead of wherever the wheel left it.
        if snap.axis & 1 != 0 && !snap.x.is_empty() {
            next_x = snap_to(next_x, &snap.x, extent.0, snap.mandatory, snap.range.0);
        }
        if snap.axis & 2 != 0 && !snap.y.is_empty() {
            next_y = snap_to(next_y, &snap.y, extent.1, snap.mandatory, snap.range.1);
        }
        if next_x == sx && next_y == sy {
            return false;
        }
        self.scroll_offsets.insert(node, (next_x, next_y));
        self.render();
        true
    }

    /// One wheel event at a viewport point: the innermost scroll container under
    /// it takes the scroll, and the document moves only when no container did.
    ///
    /// This is the one routing rule a browser has, kept here so the shell does
    /// not have to guess: a wheel over a chat log scrolls the log, a wheel over
    /// the page scrolls the page. `dy` is positive when the wheel turns down.
    /// Answers whether anything moved.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        if !x.is_finite() || !y.is_finite() || !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        if self.scroll_container_at(x, y, dx, dy) {
            return true;
        }
        // No container under the point, or it was already at its end: the page
        // scrolls, clamped to the range the last render measured.
        let next = (self.scroll_y() + dy).clamp(0.0, max_scroll_y(self));
        if next == self.scroll_y() {
            return false;
        }
        self.scroll_to(next);
        true
    }

    /// The offset a scroll container is scrolled to, as `(x, y)` CSS pixels.
    /// `(0, 0)` for a box that was never scrolled.
    pub fn scroll_offset(&self, node: u32) -> (f32, f32) {
        self.scroll_offsets
            .get(&node)
            .copied()
            .unwrap_or((0.0, 0.0))
    }
}

/// Move every scroll container's content to its offset and clip the box, on the
/// copy of the tree a frame paints.
///
/// Setting `overflow` to `hidden` on the copy is what does the clipping: the
/// display list already clips a hidden box's descendants to its padding box, so
/// the scrolled frame gets the clip for free and there is no second clip model.
/// A nested container is shifted by its ancestor's offset first and then by its
/// own, which is what scrolling a box inside a scrolled box does.
pub(crate) fn apply_scroll_offsets(root: &mut LayoutBox, offsets: &HashMap<u32, (f32, f32)>) {
    if let Some(&(sx, sy)) = offsets.get(&root.node.0) {
        if root.is_scroll_container() {
            for child in &mut root.children {
                shift_subtree(child, -sx, -sy);
            }
            root.overflow = 1;
        }
    }
    for child in &mut root.children {
        apply_scroll_offsets(child, offsets);
    }
}

/// Move a box and everything it paints by `(dx, dy)`.
fn shift_subtree(b: &mut LayoutBox, dx: f32, dy: f32) {
    b.rect.x += dx;
    b.rect.y += dy;
    for child in &mut b.children {
        shift_subtree(child, dx, dy);
    }
}

/// How far the document itself can scroll, from the last render.
fn max_scroll_y(page: &InteractivePage) -> f32 {
    let viewport = page.viewport().height;
    (page.content_height() - viewport).max(0.0)
}

/// The deepest scroll container whose padding box holds the point, in document
/// coordinates. A container nested in another wins, because that is the box a
/// wheel over it scrolls first.
fn deepest_scroll_container(b: &LayoutBox, x: f32, y: f32) -> Option<u32> {
    for child in &b.children {
        if let Some(node) = deepest_scroll_container(child, x, y) {
            return Some(node);
        }
    }
    if b.hidden || !b.is_scroll_container() {
        return None;
    }
    let pb = b.padding_rect();
    let inside = x >= pb.x && x <= pb.x + pb.width && y >= pb.y && y <= pb.y + pb.height;
    inside.then_some(b.node.0)
}

/// The snap points of one `scroll-snap-type` container, on each axis.
struct SnapPoints {
    /// 0 = none, 1 = x, 2 = y, 3 = both: the axes the container snaps on.
    axis: u8,
    /// `mandatory` (true) or `proximity` (false).
    mandatory: bool,
    /// How far a proximity snap may pull the offset, per axis, in px.
    range: (f32, f32),
    /// The offset each child's `scroll-snap-align` asks for, per axis.
    x: Vec<f32>,
    y: Vec<f32>,
}

/// The offsets a container's children stop it at, measured from the container's
/// padding box: `start` puts the child's start edge on the container's, `end`
/// its end edge, and `center` the two centres together. Only direct children
/// count, which is what a row of cards or slides needs.
fn snap_points(container: &LayoutBox) -> SnapPoints {
    let pb = container.padding_rect();
    let mut points = SnapPoints {
        axis: container.snap_axis,
        mandatory: container.snap_mandatory,
        range: (pb.width / 3.0, pb.height / 3.0),
        x: Vec::new(),
        y: Vec::new(),
    };
    if points.axis == 0 {
        return points;
    }
    for child in &container.children {
        if child.hidden || child.snap_align == 0 {
            continue;
        }
        let r = child.border_rect();
        let align = |start: f32, size: f32, snapport: f32| -> f32 {
            match child.snap_align {
                1 => start,
                2 => start - (snapport - size) / 2.0,
                _ => start - (snapport - size),
            }
            .max(0.0)
        };
        if points.axis & 1 != 0 {
            points.x.push(align(r.x - pb.x, r.width, pb.width));
        }
        if points.axis & 2 != 0 {
            points.y.push(align(r.y - pb.y, r.height, pb.height));
        }
    }
    points
}

/// The nearest snap point to `offset`, clamped to what the container can
/// scroll to. A proximity container only snaps when `offset` is already within
/// `range` of the point; a mandatory one always snaps.
fn snap_to(offset: f32, points: &[f32], extent: f32, mandatory: bool, range: f32) -> f32 {
    let nearest = points.iter().copied().min_by(|a, b| {
        (a - offset)
            .abs()
            .partial_cmp(&(b - offset).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let Some(nearest) = nearest else {
        return offset;
    };
    if !mandatory && (nearest - offset).abs() > range {
        return offset;
    }
    nearest.clamp(0.0, extent)
}

/// The box for a DOM node id, anywhere in the tree.
fn find_node(b: &LayoutBox, node: u32) -> Option<&LayoutBox> {
    if b.node.0 == node {
        return Some(b);
    }
    b.children.iter().find_map(|child| find_node(child, node))
}
