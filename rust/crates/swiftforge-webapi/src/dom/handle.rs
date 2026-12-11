pub(crate) use super::*;

mod call;
mod call_impl;
mod calls;
mod calls_read;
mod get;
mod set;

/// A `DocumentFragment` (`#fragment`) is never inserted as an element: its
/// children move into the target and the fragment is left empty, as the DOM
/// specifies. Returns those children for a fragment node, `None` otherwise.
fn fragment_kids(d: &Document, id: NodeId) -> Option<Vec<NodeId>> {
    if d.node(id).tag() == Some("#fragment") {
        Some(d.node(id).children().to_vec())
    } else {
        None
    }
}

/// Append `child` to `parent`, moving a fragment's children instead of the
/// fragment node. The children are collected before the moves (each `append`
/// detaches its node), so unwrapping a fragment into itself stays finite.
fn append_unwrapped(d: &mut Document, parent: NodeId, child: NodeId) {
    match fragment_kids(d, child) {
        Some(kids) => {
            for k in kids {
                d.append(parent, k);
            }
        }
        None => d.append(parent, child),
    }
}

/// Insert `child` into `parent` before `reference`, moving a fragment's
/// children instead of the fragment node.
fn insert_unwrapped_before(
    d: &mut Document,
    parent: NodeId,
    child: NodeId,
    reference: Option<NodeId>,
) {
    match fragment_kids(d, child) {
        Some(kids) => {
            for k in kids {
                d.insert_before(parent, k, reference);
            }
        }
        None => d.insert_before(parent, child, reference),
    }
}

impl DOMHandle {
    pub fn new(dom: SharedDom) -> Self {
        let docs = Rc::new(RefCell::new(vec![dom.clone()]));
        DOMHandle {
            dom,
            docs,
            canvases: Rc::new(RefCell::new(CanvasRegistry::new())),
        }
    }

    /// Build from a shared registry; `dom` is document 0.
    pub fn with_docs(docs: DocRegistry, dom: SharedDom) -> Self {
        DOMHandle {
            dom,
            docs,
            canvases: Rc::new(RefCell::new(CanvasRegistry::new())),
        }
    }

    /// Build from a shared registry and the canvas registry of the state it
    /// belongs to, so every context over that state shares the surfaces.
    pub fn with_docs_and_canvases(
        docs: DocRegistry,
        dom: SharedDom,
        canvases: SharedCanvases,
    ) -> Self {
        DOMHandle {
            dom,
            docs,
            canvases,
        }
    }

    /// Register a new document, returning its docKey.
    pub fn register_doc(&self, dom: SharedDom) -> usize {
        let mut docs = self.docs.borrow_mut();
        docs.push(dom);
        docs.len() - 1
    }

    /// Fetch the document for `doc_key`.
    pub fn doc(&self, doc_key: usize) -> SharedDom {
        let docs = self.docs.borrow();
        docs.get(doc_key)
            .cloned()
            .unwrap_or_else(|| self.dom.clone())
    }

    /// The docKey of a document.
    pub fn key_of(&self, dom: &SharedDom) -> usize {
        dom.borrow().doc_key
    }
}
