//! The top layer: a modal `<dialog>` paints above the page, behind its
//! `::backdrop`, and the rest of the page takes no click.
//!
//! `showModal()` records the element in `swiftforge-webapi` (it also sets the
//! `open` attribute the cascade reads). This module turns that record into the
//! box flags the display list and the hit test read: one box is lifted into the
//! top layer, everything else stays inert until the dialog closes.

use super::*;

use swiftforge_layout::Rect;
use swiftforge_layout::TopLayer;

impl InteractivePage {
    /// Mark the box of the modal dialog, if the page has one, on the tree the
    /// display list is built from.
    ///
    /// A browser centres a modal dialog the author did not place and dims the
    /// page with the UA `::backdrop`. The box is out of flow already (the UA
    /// stylesheet makes a `dialog` absolute), so the page moves its subtree to
    /// the middle of the viewport, and the display list paints it last.
    pub(super) fn apply_modal(&self, root: &mut LayoutBox) {
        let Some(node) = swiftforge_webapi::modal_dialog(0) else {
            return;
        };
        // A dialog without `open` (removed by `removeAttribute`, say) is not on
        // screen: its backdrop must not be either.
        if self.dom.borrow().node(node).attributes().get("open").is_none() {
            return;
        }
        let viewport = self.viewport;
        let Some(b) = find_box_mut(root, node) else {
            return;
        };
        if b.off_left.is_nan() && b.off_top.is_nan() {
            let width = b.rect.width + b.padding.horizontal() + b.border.horizontal();
            let height = b.rect.height + b.padding.vertical() + b.border.vertical();
            let left = b.rect.x - b.padding.left - b.border.left;
            let top = b.rect.y - b.padding.top - b.border.top;
            let dx = ((viewport.width - width) / 2.0 - left).max(0.0);
            let dy = ((viewport.height - height) / 2.0 - top).max(0.0);
            shift_box(b, dx, dy);
        }
        let (colour, opacity) = b.backdrop_colour.unwrap_or(((0, 0, 0), 0.1));
        b.fixed = true;
        b.top_layer = Some(TopLayer {
            backdrop: Rect::new(0.0, 0.0, viewport.width, viewport.height),
            colour,
            opacity,
        });
    }

    /// Whether `node` is `root` or inside it: a click on anything else lies
    /// outside the dialog or popover that `root` names.
    pub(super) fn in_subtree(&self, node: NodeId, root: NodeId) -> bool {
        let d = self.dom.borrow();
        let mut current = Some(node);
        while let Some(id) = current {
            if id == root {
                return true;
            }
            current = d.node(id).parent();
        }
        false
    }
}

/// The box for `node` in this tree, for a walk that marks it.
pub(super) fn find_box_mut<'a>(b: &'a mut LayoutBox, node: NodeId) -> Option<&'a mut LayoutBox> {
    if b.node == node {
        return Some(b);
    }
    b.children
        .iter_mut()
        .find_map(|child| find_box_mut(child, node))
}

/// Move a box and everything it paints to a new place.
fn shift_box(b: &mut LayoutBox, dx: f32, dy: f32) {
    b.rect.x += dx;
    b.rect.y += dy;
    for child in &mut b.children {
        shift_box(child, dx, dy);
    }
}
