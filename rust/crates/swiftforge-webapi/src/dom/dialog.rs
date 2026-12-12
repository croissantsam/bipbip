//! Which element is a modal dialog in each document.
//!
//! `dialog.showModal()` sets the dialog's `open` attribute and records the
//! element here. The page reads it after a script runs: it lifts that element's
//! box into the top layer and paints its `::backdrop` first. Only a `close()`
//! on that same element, or `open = false`, clears the record; `show()` on
//! another dialog leaves it in place. State is per thread, like the `:focus`
//! chain (every page runs on the thread that made it).

use std::cell::RefCell;

use swiftforge_dom::NodeId;

thread_local! {
    /// The document and element the last `showModal()` opened.
    static MODAL: RefCell<Option<(usize, NodeId)>> = const { RefCell::new(None) };
}

/// Record `node` as `doc_key`'s modal dialog. Only `showModal()` calls this:
/// `show()` opens a dialog in flow and must leave the top layer alone.
pub(crate) fn set(doc_key: usize, node: NodeId) {
    MODAL.with(|m| *m.borrow_mut() = Some((doc_key, node)));
}

/// Clear `doc_key`'s entry when `node` is the dialog it names. A `close()` on
/// another dialog must not close this one's top layer.
pub(crate) fn close(doc_key: usize, node: NodeId) {
    MODAL.with(|m| {
        let mut slot = m.borrow_mut();
        if *slot == Some((doc_key, node)) {
            *slot = None;
        }
    });
}

/// The modal dialog of `doc_key`, if it has one.
pub(crate) fn modal_in(doc_key: usize) -> Option<NodeId> {
    MODAL.with(|m| match *m.borrow() {
        Some((key, node)) if key == doc_key => Some(node),
        _ => None,
    })
}

/// Forget the modal dialog. A fresh page calls this so one document never
/// inherits another's top layer.
pub(crate) fn clear() {
    MODAL.with(|m| *m.borrow_mut() = None);
}
