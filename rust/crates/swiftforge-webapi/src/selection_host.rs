//! The page host's half of the selection contract (`swiftforge_selection::Host`).
//!
//! `Range`/`Selection` live in their own crate (ADR 0051). They need the
//! documents, the node wrappers and one selection object per document. This is
//! where `WebState` answers them; the wrapper layout (`__nodeId`/`__docKey`)
//! stays here, so no other crate has to know it.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::Value;

use crate::context::WebState;
use crate::dom::{unwrap_doc_key, unwrap_node, wrap_node_keyed};

impl swiftforge_selection::Host for WebState {
    fn document(&self, doc_key: usize) -> Rc<RefCell<Document>> {
        // The same registry `DOMHandle::doc` reads: a key past the end answers
        // the main document, as it does everywhere else.
        self.documents
            .borrow()
            .get(doc_key)
            .cloned()
            .unwrap_or_else(|| self.dom.clone())
    }

    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value {
        wrap_node_keyed(&self.document(doc_key), doc_key, node)
    }

    fn node_of(&self, value: &Value) -> Option<(usize, NodeId)> {
        Some((unwrap_doc_key(value), unwrap_node(value)?))
    }

    fn selection(&self, doc_key: usize) -> Option<Value> {
        self.selection.borrow().get(&doc_key).cloned()
    }

    fn set_selection(&self, doc_key: usize, value: Value) {
        self.selection.borrow_mut().insert(doc_key, value);
    }

    /// A `contenteditable` host that holds the caret answers with its own
    /// selection, so `window.getSelection()` reads what a key just moved. A
    /// focused text control keeps its own `selectionStart` family instead.
    fn editable_selection(&self, doc_key: usize) -> Option<(NodeId, usize, NodeId, usize)> {
        let node = crate::dom::focus::focused_in(doc_key)?;
        let dom = self.document(doc_key);
        let d = dom.borrow();
        let root = swiftforge_editing::editable_root(&d, node)?;
        let (anchor, focus) = swiftforge_editing::selection_in(&d, doc_key, root)?;
        Some((anchor.text, anchor.offset, focus.text, focus.offset))
    }
}
