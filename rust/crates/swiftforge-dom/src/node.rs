//! Node kinds and the node record.

use crate::attributes::Attributes;
use crate::document::NodeId;

/// The kind of a DOM node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Element,
    Text,
    Comment,
}

/// A single DOM node. Stored inline in the document arena.
#[derive(Debug, Clone)]
pub struct Node {
    kind: NodeKind,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    attributes: Attributes,
    data: NodeData,
}

/// Kind-specific payload.
#[derive(Debug, Clone)]
pub enum NodeData {
    /// Document nodes carry no payload.
    Document,
    /// Element tag name (already lowercased for HTML).
    Element { tag: String },
    /// Text content.
    Text { text: String },
    /// Comment text.
    Comment { text: String },
}

impl Node {
    pub(crate) fn new_document() -> Self {
        Node {
            kind: NodeKind::Document,
            parent: None,
            children: Vec::new(),
            attributes: Attributes::default(),
            data: NodeData::Document,
        }
    }

    pub(crate) fn new_element(tag: String) -> Self {
        Node {
            kind: NodeKind::Element,
            parent: None,
            children: Vec::new(),
            attributes: Attributes::default(),
            data: NodeData::Element { tag },
        }
    }

    pub(crate) fn new_text(text: String) -> Self {
        Node {
            kind: NodeKind::Text,
            parent: None,
            children: Vec::new(),
            attributes: Attributes::default(),
            data: NodeData::Text { text },
        }
    }

    pub(crate) fn new_comment(text: String) -> Self {
        Node {
            kind: NodeKind::Comment,
            parent: None,
            children: Vec::new(),
            attributes: Attributes::default(),
            data: NodeData::Comment { text },
        }
    }

    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    pub fn attributes(&self) -> &Attributes {
        &self.attributes
    }

    pub fn attributes_mut(&mut self) -> &mut Attributes {
        &mut self.attributes
    }

    /// Tag name for elements, otherwise `None`.
    pub fn tag(&self) -> Option<&str> {
        match &self.data {
            NodeData::Element { tag } => Some(tag),
            _ => None,
        }
    }

    /// Text for comment nodes, otherwise `None`.
    pub fn comment_text(&self) -> Option<&str> {
        match &self.data {
            NodeData::Comment { text } => Some(text),
            _ => None,
        }
    }

    /// Text for text nodes, otherwise `None`.
    pub fn text(&self) -> Option<&str> {
        match &self.data {
            NodeData::Text { text } => Some(text),
            _ => None,
        }
    }

    /// Replace a text/comment node's payload. Returns `false` for other kinds.
    pub fn set_text(&mut self, text: String) -> bool {
        match &mut self.data {
            NodeData::Text { text: t } | NodeData::Comment { text: t } => {
                *t = text;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn children_mut(&mut self) -> &mut Vec<NodeId> {
        &mut self.children
    }

    pub(crate) fn set_parent(&mut self, parent: Option<NodeId>) {
        self.parent = parent;
    }
}