//! Which document and element hold focus.
//!
//! A browser answers `document.activeElement` and `document.hasFocus()` from the
//! focused element and from whether the document's browsing context has system
//! focus. This engine has one active page and no window-focus channel, so the
//! rule is the one its data can support: the element `focus()` was last called
//! on is the active element, its document has focus, and a document with no
//! focused element is focused only when it is the page's own (`docKey` 0). A
//! frame therefore reports `false` until something in it takes focus, which is
//! what CodeMirror checks before it starts its input observers.
//!
//! State is per thread, like the `:focus` chain in `swiftforge-css` (every page
//! runs on the thread that made it).

use std::cell::RefCell;

use swiftforge_dom::NodeId;

thread_local! {
    /// The document and element `focus()` last reached.
    static FOCUS: RefCell<Option<(usize, NodeId)>> = const { RefCell::new(None) };
}

/// Record that `node` in `doc_key` took focus, or that it lost it.
///
/// A `blur` only clears the entry when it names the element that holds it: a
/// blur on another element must not move focus away.
pub(crate) fn set_focused(doc_key: usize, node: Option<NodeId>) {
    FOCUS.with(|f| {
        let mut slot = f.borrow_mut();
        match node {
            Some(id) => *slot = Some((doc_key, id)),
            None => {
                if slot.map(|(key, _)| key) == Some(doc_key) {
                    *slot = None;
                }
            }
        }
    });
}

/// The element that has focus in `doc_key`, if the focused element is in it.
pub(crate) fn focused_in(doc_key: usize) -> Option<NodeId> {
    FOCUS.with(|f| match *f.borrow() {
        Some((key, node)) if key == doc_key => Some(node),
        _ => None,
    })
}

/// Whether `doc_key` holds focus: it owns the focused element, or nothing is
/// focused and it is the page's own document.
pub(crate) fn has_focus(doc_key: usize) -> bool {
    FOCUS.with(|f| match *f.borrow() {
        Some((key, _)) => key == doc_key,
        None => doc_key == 0,
    })
}

/// Forget the focused element. A fresh page calls this so one document never
/// inherits another's focus.
pub(crate) fn clear() {
    FOCUS.with(|f| *f.borrow_mut() = None);
}
