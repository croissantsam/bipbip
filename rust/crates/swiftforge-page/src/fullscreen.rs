//! Fullscreen, seen from the page: the element the engine says is in fullscreen,
//! leaving it (`Escape` or a script), and whether it is on.
//!
//! The state and the event live in `swiftforge-webapi` (`fullscreen.rs`); this
//! module is what the host loop and the shell read. Escape leaves fullscreen
//! before a key reaches a focused control, as a browser handles it, so the key
//! does not also reach the page.

use crate::interactive::InteractivePage;

impl InteractivePage {
    /// The element in fullscreen, if any. The shell sizes the page to the screen
    /// when it is `Some`.
    pub fn fullscreen_element(&self) -> Option<swiftforge_dom::NodeId> {
        self.ctx
            .fullscreen_element()
            .filter(|(doc_key, _)| *doc_key == 0)
            .map(|(_, node)| node)
    }

    /// Whether this document holds an element in fullscreen.
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen_element().is_some()
    }

    /// Leave fullscreen, firing `fullscreenchange` at the document. Returns
    /// whether anything changed.
    pub fn exit_fullscreen(&mut self) -> bool {
        if self.ctx.fullscreen_element().is_none() {
            return false;
        }
        self.ctx.set_fullscreen_element(None);
        let root = self.dom().borrow().root();
        self.dispatch(root.0, "fullscreenchange");
        true
    }

    /// Enter fullscreen with `node`, firing `fullscreenchange` at the document.
    /// This is the host path (`requestFullscreen` from script goes through the
    /// same state); a shell that offers its own "enter fullscreen" control calls
    /// it.
    pub fn enter_fullscreen(&mut self, node: swiftforge_dom::NodeId) -> bool {
        if self.fullscreen_element() == Some(node) {
            return false;
        }
        self.ctx.set_fullscreen_element(Some((0, node)));
        let root = self.dom().borrow().root();
        self.dispatch(root.0, "fullscreenchange");
        true
    }
}
