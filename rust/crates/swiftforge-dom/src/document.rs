//! The document arena and its public mutation API.

use std::cell::Cell;
use std::rc::Rc;

use crate::node::Node;

/// Stable handle to a node in a [`Document`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

/// Arena-backed DOM tree. The first node (id 0) is always the document root.
#[derive(Debug)]
pub struct Document {
    nodes: Vec<Node>,
    /// Per-document key (docKey) for per-frame identity. Main document = 0.
    pub doc_key: usize,
    /// Bumped by every write a selector could notice: an attribute change, or a
    /// child inserted, removed or moved. Text is not one of them — no selector
    /// reads text — so a text update keeps the style cache valid.
    style_rev: Rc<Cell<u64>>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// Create an empty document with a root document node.
    pub fn new() -> Self {
        Document {
            nodes: vec![Node::new_document()],
            doc_key: 0,
            style_rev: Rc::new(Cell::new(1)),
        }
    }

    /// Create an empty document with an explicit docKey (nested frame).
    pub fn with_key(doc_key: usize) -> Self {
        Document {
            nodes: vec![Node::new_document()],
            doc_key,
            style_rev: Rc::new(Cell::new(1)),
        }
    }

    /// Set the docKey for this document.
    pub fn set_doc_key(&mut self, doc_key: usize) {
        self.doc_key = doc_key;
    }

    /// The document root node id (always 0).
    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    /// The current style revision: what a selector can see has changed when this
    /// value differs from the one a cached style was computed at.
    ///
    /// It is bumped by attribute writes and by structural changes, never by
    /// text, so a frame that only changed text can reuse every computed style.
    pub fn style_revision(&self) -> u64 {
        self.style_rev.get()
    }

    fn bump_style_rev(&self) {
        self.style_rev.set(self.style_rev.get().wrapping_add(1));
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    fn alloc(&mut self, mut node: Node) -> NodeId {
        // Every node shares the document's revision, so any later attribute
        // write on it is visible to the style cache.
        node.attributes_mut().attach_revision(Rc::clone(&self.style_rev));
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(node);
        id
    }

    /// Create a detached element node.
    pub fn create_element(&mut self, tag: &str) -> NodeId {
        self.alloc(Node::new_element(tag.to_ascii_lowercase()))
    }

    /// Create a detached text node.
    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.alloc(Node::new_text(text.to_string()))
    }

    /// Create a detached comment node.
    pub fn create_comment(&mut self, text: &str) -> NodeId {
        self.alloc(Node::new_comment(text.to_string()))
    }

    /// Append `child` to `parent`, setting the parent link. Detaches `child`
    /// from any previous parent first (DOM move semantics).
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        if parent == child { return; }
        self.remove(child);
        self.node_mut(child).set_parent(Some(parent));
        self.node_mut(parent).children_mut().push(child);
        self.bump_style_rev();
    }

    /// Insert `child` before `reference` within the same parent. If `reference`
    /// is `None`, append. Detaches `child` from any previous parent first.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, reference: Option<NodeId>) {
        if parent == child { return; }
        self.remove(child);
        self.node_mut(child).set_parent(Some(parent));
        let children = self.node_mut(parent).children_mut();
        match reference {
            Some(reference) => {
                let pos = children.iter().position(|&c| c == reference).unwrap_or(children.len());
                children.insert(pos, child);
            }
            None => children.push(child),
        }
        self.bump_style_rev();
    }

    /// Remove `node` from its parent (if any). The node is detached, not freed.
    pub fn remove(&mut self, node: NodeId) {
        if let Some(parent) = self.node(node).parent() {
            self.node_mut(parent).children_mut().retain(|&c| c != node);
            self.node_mut(node).set_parent(None);
            self.bump_style_rev();
        }
    }

    /// Depth-first pre-order traversal of the subtree rooted at `id`.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.collect_descendants(id, &mut out);
        out
    }

    fn collect_descendants(&self, id: NodeId, out: &mut Vec<NodeId>) {
        for &child in self.node(id).children() {
            out.push(child);
            self.collect_descendants(child, out);
        }
    }

    /// Find the first element with the given id attribute in the subtree.
    pub fn get_element_by_id(&self, id: NodeId, wanted: &str) -> Option<NodeId> {
        for candidate in self.descendants(id) {
            let n = self.node(candidate);
            if n.kind() == crate::node::NodeKind::Element && n.attributes().get("id") == Some(wanted) {
                return Some(candidate);
            }
        }
        None
    }

    /// Text content of a node: concatenation of descendant text nodes.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut s = String::new();
        self.collect_text(id, &mut s);
        s
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        if let Some(text) = self.node(id).text() {
            out.push_str(text);
        }
        for &child in self.node(id).children() {
            self.collect_text(child, out);
        }
    }

    /// The text of the document's first `<title>` element.
    ///
    /// This is the document's title as a browser reports it: the element's text
    /// content. An *element's* `title` is its `title` attribute, which is the
    /// DOM binding's business, not this one.
    ///
    /// Contract: always a `String`, and `""` when the document has no
    /// `<title>` element — an absent title is an empty title, not a missing
    /// value. That is what the web platform reports (the binding surfaces this
    /// as `document.title === ''`, never `undefined`), so callers compare the
    /// string directly instead of unwrapping an `Option`.
    pub fn title(&self) -> String {
        self.find_element("title")
            .map(|id| self.text_content(id))
            .unwrap_or_default()
    }

    /// Set the document's title, creating the `<title>` element — and the
    /// `<head>` and `<html>` it needs — when the document has none, as the
    /// HTML spec's `title` setter does.
    pub fn set_title(&mut self, title: &str) {
        let target = match self.find_element("title") {
            Some(id) => id,
            None => {
                let head = self.head_or_create();
                let id = self.create_element("title");
                self.append(head, id);
                id
            }
        };
        let children: Vec<NodeId> = self.node(target).children().to_vec();
        for child in children {
            self.remove(child);
        }
        let text = self.create_text(title);
        self.append(target, text);
    }

    /// The first element with `tag` in the document, in tree order.
    fn find_element(&self, tag: &str) -> Option<NodeId> {
        self.descendants(self.root()).into_iter().find(|&id| {
            let node = self.node(id);
            node.kind() == crate::node::NodeKind::Element && node.tag() == Some(tag)
        })
    }

    /// The document's `<head>`, created under an `<html>` element that is
    /// created too when the document has neither.
    fn head_or_create(&mut self) -> NodeId {
        if let Some(head) = self.find_element("head") {
            return head;
        }
        let html = match self.find_element("html") {
            Some(html) => html,
            None => {
                let html = self.create_element("html");
                let root = self.root();
                self.append(root, html);
                html
            }
        };
        let head = self.create_element("head");
        self.append(html, head);
        head
    }
}