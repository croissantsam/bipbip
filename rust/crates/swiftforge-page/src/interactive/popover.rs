//! Popovers: an open popover paints above the whole page, and a click outside
//! it or `Escape` closes it.
//!
//! `showPopover()` and a click on a `popovertarget` control record the element
//! in `swiftforge-webapi`; the cascade reads that record as `:popover-open`,
//! which is what gives the box a display. This module turns the record into
//! the box flag the display list reads, and serves the two dismissals a
//! browser gives. Unlike a modal dialog a popover has no `::backdrop`, so the
//! page under it stays visible and clickable.

use super::*;

use swiftforge_dom::Document;
use swiftforge_layout::Rect;
use swiftforge_layout::TopLayer;

impl InteractivePage {
    /// Mark the box of the open popover, if there is one, on the tree the
    /// display list is built from.
    ///
    /// The box keeps the place the author gave it and is painted last, over
    /// every stacking context on the page. A zero-opacity backdrop says so:
    /// the display list emits no dimming sheet for a popover.
    ///
    /// A modal dialog owns the top layer: while one is open the popover is not
    /// lifted, so the dialog and its `::backdrop` stay above it and the page
    /// behind it stays dimmed. The popover comes forward when the dialog
    /// closes, because this runs again on that frame.
    pub(super) fn apply_popover(&self, root: &mut LayoutBox) {
        if swiftforge_webapi::modal_dialog(0).is_some() {
            return;
        }
        let Some(node) = swiftforge_webapi::open_popover(0) else {
            return;
        };
        let Some(b) = super::dialog::find_box_mut(root, node) else {
            return;
        };
        b.fixed = true;
        b.top_layer = Some(TopLayer {
            backdrop: Rect::new(0.0, 0.0, 0.0, 0.0),
            colour: (0, 0, 0),
            opacity: 0.0,
        });
    }

    /// Close the open popover, if any, through the same call a click makes so
    /// its `beforetoggle` and `toggle` events run. Returns whether one was
    /// open, so `Escape` can report that the page took the key.
    pub(super) fn close_popover(&mut self) -> bool {
        let Some(node) = swiftforge_webapi::open_popover(0) else {
            return false;
        };
        swiftforge_webapi::call_popover(&self.ctx, 0, node, "hidePopover", &mut self.interp);
        true
    }

    /// Serve the popover rules a click follows: a `popovertarget` control
    /// shows, hides or toggles the popover it names (its
    /// `popovertargetaction`), and a click outside an open popover closes it
    /// ("light dismiss"). The click still goes on to focus what it hit, as in a
    /// browser.
    pub(super) fn popover_click(&mut self, x: f32, y: f32) {
        let hit = self.element_at(x, y);
        let open = swiftforge_webapi::open_popover(0);
        if let Some((target, action)) = hit.and_then(|node| self.popovertarget_of(node)) {
            // The click goes through the same call a script makes, so the
            // element fires `beforetoggle` and `toggle` either way.
            let method = match action.as_str() {
                "show" => "showPopover",
                "hide" => "hidePopover",
                _ => "togglePopover",
            };
            swiftforge_webapi::call_popover(&self.ctx, 0, target, method, &mut self.interp);
            return;
        }
        let Some(open) = open else {
            return;
        };
        // A click inside the popover leaves it open; one on the page or on
        // empty canvas gives it back.
        if !hit.is_some_and(|node| self.in_subtree(node, open)) {
            swiftforge_webapi::call_popover(&self.ctx, 0, open, "hidePopover", &mut self.interp);
        }
    }

    /// What a click on `node` does to a popover: the `popovertarget` of `node`
    /// or of its nearest ancestor that has one, resolved in this document,
    /// with the `popovertargetaction` beside it. A missing or unknown action
    /// toggles, as in a browser.
    fn popovertarget_of(&self, node: NodeId) -> Option<(NodeId, String)> {
        let d = self.dom.borrow();
        let mut current = Some(node);
        while let Some(id) = current {
            let n = d.node(id);
            if let Some(target) = n.attributes().get("popovertarget") {
                let target = target.trim();
                if !target.is_empty() {
                    let action = match n.attributes().get("popovertargetaction") {
                        Some(a @ ("show" | "hide")) => a,
                        _ => "toggle",
                    };
                    return by_id(&d, target).map(|id| (id, action.to_string()));
                }
            }
            current = n.parent();
        }
        None
    }
}

/// The element whose `id` is `id` in `doc`.
fn by_id(doc: &Document, id: &str) -> Option<NodeId> {
    fn walk(doc: &Document, node: NodeId, id: &str) -> Option<NodeId> {
        if doc.node(node).attributes().get("id") == Some(id) {
            return Some(node);
        }
        doc.node(node)
            .children()
            .iter()
            .find_map(|&child| walk(doc, child, id))
    }
    walk(doc, doc.root(), id)
}
