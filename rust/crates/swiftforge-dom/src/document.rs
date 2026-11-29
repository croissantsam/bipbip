//! The document arena and its public mutation API.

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
        }
    }

    /// Create an empty document with an explicit docKey (nested frame).
    pub fn with_key(doc_key: usize) -> Self {
        Document {
            nodes: vec![Node::new_document()],
            doc_key,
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

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    fn alloc(&mut self, node: Node) -> NodeId {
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
    }

    /// Remove `node` from its parent (if any). The node is detached, not freed.
    pub fn remove(&mut self, node: NodeId) {
        if let Some(parent) = self.node(node).parent() {
            self.node_mut(parent).children_mut().retain(|&c| c != node);
            self.node_mut(node).set_parent(None);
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
}