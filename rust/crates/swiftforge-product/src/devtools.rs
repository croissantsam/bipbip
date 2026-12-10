//! The DevTools DOM tree: the page's elements, flattened in tree order.
//!
//! A snapshot, not a live view: the shell asks for it when the dev tools panel
//! is open, and the node handles in it stay valid across a rebuild because they
//! are the DOM's own [`NodeId`]s.

use swiftforge_dom::{Document, NodeId, NodeKind};

use swiftforge_page::InteractivePage;

/// One element of the document, with the depth it sits at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomNode {
    /// The DOM handle, stable across mutations.
    pub node: NodeId,
    /// 0 for `<html>`, 1 for its children, and so on.
    pub depth: usize,
    pub tag: String,
    pub id: Option<String>,
    pub class: Option<String>,
}

/// The document's elements in tree order (a pre-order walk, as a dev tools DOM
/// panel lists them), each with the depth a tree view indents it by.
pub fn dom_snapshot(page: &InteractivePage) -> Vec<DomNode> {
    let dom = page.dom();
    let doc = dom.borrow();
    dom_snapshot_of(&doc)
}

/// The same walk over a document the caller already holds.
pub fn dom_snapshot_of(doc: &Document) -> Vec<DomNode> {
    let mut out = Vec::new();
    walk(doc, doc.root(), 0, &mut out);
    out
}

fn walk(doc: &Document, parent: NodeId, depth: usize, out: &mut Vec<DomNode>) {
    for &child in doc.node(parent).children() {
        if doc.node(child).kind() != NodeKind::Element {
            continue;
        }
        let node = doc.node(child);
        let attributes = node.attributes();
        out.push(DomNode {
            node: child,
            depth,
            tag: node.tag().unwrap_or_default().to_string(),
            id: attributes.get("id").map(|v| v.to_string()),
            class: attributes.get("class").map(|v| v.to_string()),
        });
        walk(doc, child, depth + 1, out);
    }
}
