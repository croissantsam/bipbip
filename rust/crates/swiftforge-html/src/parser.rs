//! A pragmatic tree builder: stack of open elements, void elements, implied
//! html/head/body, and basic end-tag recovery. Not a full HTML5 tree builder.

use swiftforge_dom::{Document, NodeId};

use crate::tokenizer::{tokenize, Token, TokenKind};

/// Elements that never have children.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Parse an HTML string into a [`Document`].
pub fn parse(input: &str) -> Document {
    let tokens = tokenize(input);
    TreeBuilder::new().build(tokens)
}

struct TreeBuilder {
    doc: Document,
    stack: Vec<NodeId>,
}

impl TreeBuilder {
    fn new() -> Self {
        TreeBuilder {
            doc: Document::new(),
            stack: Vec::new(),
        }
    }

    fn current(&self) -> NodeId {
        *self.stack.last().unwrap_or(&self.doc.root())
    }

    fn build(mut self, tokens: Vec<Token>) -> Document {
        // Ensure a minimal html/head/body skeleton exists.
        let html = self.doc.create_element("html");
        self.doc.append(self.doc.root(), html);
        self.stack.push(html);

        let head = self.doc.create_element("head");
        self.doc.append(html, head);
        self.stack.push(head);

        let body = self.doc.create_element("body");
        self.doc.append(html, body);
        // Leave head on the stack below body? No: pop head, push body.
        self.stack.pop();
        self.stack.push(body);

        let mut saw_body_content = false;

        for token in tokens {
            match token.kind {
                TokenKind::Eof => break,
                TokenKind::Doctype => { /* ignored for M1 */ }
                TokenKind::Comment(text) => {
                    let c = self.doc.create_comment(&text);
                    let parent = self.current();
                    self.doc.append(parent, c);
                }
                TokenKind::Text(text) => {
                    if text.is_empty() {
                        continue;
                    }
                    // Route leading whitespace-only text in head to head.
                    let parent = self.current();
                    let t = self.doc.create_text(&text);
                    self.doc.append(parent, t);
                    saw_body_content = true;
                }
                TokenKind::StartTag {
                    name,
                    attributes,
                    self_closing,
                } => {
                    self.start_tag(name, attributes, self_closing, &mut saw_body_content);
                }
                TokenKind::EndTag { name } => {
                    self.end_tag(&name);
                }
            }
        }

        let _ = saw_body_content;
        self.doc
    }

    fn start_tag(
        &mut self,
        name: String,
        attributes: Vec<(String, String)>,
        self_closing: bool,
        _saw_body: &mut bool,
    ) {
        // A few structural tags map onto the implied skeleton.
        match name.as_str() {
            "html" | "head" | "body" => {
                // Merge attributes onto the existing implied element if present.
                if let Some(existing) = self.find_in_stack(&name) {
                    for (k, v) in attributes {
                        self.doc.node_mut(existing).attributes_mut().set(k, v);
                    }
                    return;
                }
            }
            _ => {}
        }

        let node = self.doc.create_element(&name);
        for (k, v) in attributes {
            self.doc.node_mut(node).attributes_mut().set(k, v);
        }
        let parent = self.current();
        self.doc.append(parent, node);

        if self_closing || VOID_ELEMENTS.contains(&name.as_str()) {
            return;
        }
        self.stack.push(node);
    }

    fn end_tag(&mut self, name: &str) {
        // Pop to the nearest matching open element (basic recovery).
        if let Some(pos) = self.stack.iter().rposition(|&id| {
            self.doc.node(id).tag() == Some(name)
        }) {
            self.stack.truncate(pos);
        }
        // Unmatched end tags are ignored.
    }

    fn find_in_stack(&self, name: &str) -> Option<NodeId> {
        self.stack
            .iter()
            .rev()
            .find(|&&id| self.doc.node(id).tag() == Some(name))
            .copied()
    }
}