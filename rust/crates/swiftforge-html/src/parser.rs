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

/// Parse HTML that belongs inside an element (an `innerHTML` string).
///
/// Every top-level node lands in the implied `<body>`, in source order: a
/// leading comment or text node must not be left behind in `<head>`, which is
/// where the document parser puts content before the first body element.
pub fn parse_fragment(input: &str) -> Document {
    let tokens = tokenize(input);
    let mut builder = TreeBuilder::new();
    builder.in_head = false;
    let body = builder.body;
    builder.stack = vec![body];
    builder.build(tokens)
}

/// Elements that belong in `<head>`; seeing one keeps us in the head phase.
const HEAD_ELEMENTS: &[&str] = &[
    "base", "link", "meta", "style", "title", "script", "noscript", "template",
];

struct TreeBuilder {
    doc: Document,
    stack: Vec<NodeId>,
    /// The implied `<html>` element.
    html: NodeId,
    /// The implied `<head>` element (children land here during the head phase).
    head: NodeId,
    /// The implied `<body>` element.
    body: NodeId,
    /// Whether we are still collecting head content.
    in_head: bool,
}

impl TreeBuilder {
    fn new() -> Self {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        doc.append(doc.root(), html);
        let head = doc.create_element("head");
        doc.append(html, head);
        let body = doc.create_element("body");
        doc.append(html, body);
        TreeBuilder {
            doc,
            stack: vec![html],
            html,
            head,
            body,
            in_head: true,
        }
    }

    fn current(&self) -> NodeId {
        *self.stack.last().unwrap_or(&self.doc.root())
    }

    fn build(mut self, tokens: Vec<Token>) -> Document {
        // The skeleton (html/head/body) is created in `new()`; head stays on
        // the stack until `</head>` (or the first body-only element) so the
        // source's own head content lands in *the* head — not in a duplicate
        // `<head>` nested inside `<body>`.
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
                    // Whitespace in head is ignorable; real text switches to
                    // body — unless we're inside an open head element such as
                    // `<script>`/`<style>`, whose text belongs to that element.
                    if self.in_head && text.trim().is_empty() {
                        continue;
                    }
                    if self.in_head && self.current() == self.head {
                        self.enter_body();
                    }
                    let parent = self.current();
                    let t = self.doc.create_text(&text);
                    self.doc.append(parent, t);
                }
                TokenKind::StartTag {
                    name,
                    attributes,
                    self_closing,
                } => {
                    self.start_tag(name, attributes, self_closing);
                }
                TokenKind::EndTag { name } => {
                    self.end_tag(&name);
                }
            }
        }

        // Anything still open in head phase: close it so body exists on stack.
        if self.in_head {
            self.enter_body();
        }
        self.doc
    }

    /// Close `<head>` and make `<body>` the current insertion point.
    fn enter_body(&mut self) {
        self.in_head = false;
        self.stack.clear();
        self.stack.push(self.html);
        self.stack.push(self.body);
    }

    fn start_tag(
        &mut self,
        name: String,
        attributes: Vec<(String, String)>,
        self_closing: bool,
    ) {
        // Structural tags map onto the implied skeleton: merge attributes,
        // never create a duplicate element.
        match name.as_str() {
            "html" => {
                for (k, v) in attributes {
                    self.doc.node_mut(self.html).attributes_mut().set(k, v);
                }
                return;
            }
            "head" => {
                for (k, v) in attributes {
                    self.doc.node_mut(self.head).attributes_mut().set(k, v);
                }
                // An explicit `<head>` (re)opens the head phase.
                self.in_head = true;
                self.stack.clear();
                self.stack.push(self.html);
                self.stack.push(self.head);
                return;
            }
            "body" => {
                for (k, v) in attributes {
                    self.doc.node_mut(self.body).attributes_mut().set(k, v);
                }
                if self.in_head {
                    self.enter_body();
                }
                return;
            }
            _ => {}
        }

        // A non-head element while in head phase closes `<head>` implicitly.
        if self.in_head && !HEAD_ELEMENTS.contains(&name.as_str()) {
            self.enter_body();
        }

        let node = self.doc.create_element(&name);
        for (k, v) in attributes {
            self.doc.node_mut(node).attributes_mut().set(k, v);
        }
        let parent = self.current();
        self.doc.append(parent, node);

        if (self_closing && self.is_foreign(&name)) || VOID_ELEMENTS.contains(&name.as_str()) {
            return;
        }
        self.stack.push(node);
    }

    /// Whether `name` starts an element in SVG/MathML content, where the
    /// self-closing flag means something. HTML ignores it (`<div/>` stays open),
    /// as browsers do; `foreignObject` switches back to HTML inside.
    fn is_foreign(&self, name: &str) -> bool {
        if matches!(name, "svg" | "math") {
            return true;
        }
        for &id in self.stack.iter().rev() {
            match self.doc.node(id).tag() {
                Some("svg") | Some("math") => return true,
                Some("foreignobject") => return false,
                _ => {}
            }
        }
        false
    }

    fn end_tag(&mut self, name: &str) {
        match name {
            // Never pop past the skeleton: `</body>`/`</html>` leave the body
            // current so trailing content still lands in the body.
            "body" | "html" => return,
            "head" => {
                if self.in_head {
                    self.enter_body();
                }
                return;
            }
            _ => {}
        }
        // Pop to the nearest matching open element (basic recovery).
        if let Some(pos) = self.stack.iter().rposition(|&id| {
            self.doc.node(id).tag() == Some(name)
        }) {
            self.stack.truncate(pos);
        }
        // Unmatched end tags are ignored.
    }
}