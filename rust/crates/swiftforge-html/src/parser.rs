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
    parse_fragment_in_context(input, "body")
}

/// Parse HTML that belongs inside `context` (an element tag name), as
/// `innerHTML` on that element does.
///
/// The returned document's `<body>` holds one `context` element, and the
/// parsed nodes are its children: `<tr>` parsed in `"table"` stays a row of a
/// table instead of becoming a stray child of the body. A caller that sets
/// `element.innerHTML` copies those children. A context of `"body"` (or an
/// empty or `"html"` name) gives the plain body fragment above.
///
/// Content the table model fosters still lands before the context element, as
/// it does in a document, so a caller that needs it reads the body's children,
/// not only the context element's.
pub fn parse_fragment_in_context(input: &str, context: &str) -> Document {
    let tokens = tokenize(input);
    let mut builder = TreeBuilder::new();
    builder.in_head = false;
    let body = builder.body;
    builder.stack = vec![body];
    if !matches!(context, "" | "body" | "html") {
        let node = builder.doc.create_element(context);
        builder.doc.append(body, node);
        builder.stack.push(node);
    }
    builder.build(tokens)
}

/// Elements that belong in `<head>`; seeing one keeps us in the head phase.
const HEAD_ELEMENTS: &[&str] = &[
    "base", "link", "meta", "style", "title", "script", "noscript", "template",
];

/// Start tags that close an open `<p>`, as the HTML spec lists them. Without
/// this a table, a list or a heading nests inside the paragraph, and the
/// paragraph's own text wraps around it.
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "dialog", "div", "dl", "fieldset",
    "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hgroup", "hr", "main", "menu", "nav", "ol", "p", "pre", "section", "table", "ul",
];

/// Start tags a table context can hold. Any other content between the rows is
/// fostered in front of the table (see `table_foster_target`).
const TABLE_CONTENT: &[&str] = &[
    "caption", "col", "colgroup", "tbody", "td", "tfoot", "th", "thead", "tr",
    "script", "style", "template",
];

/// Elements the tree builder reopens after a mismatched end tag (the HTML
/// spec's formatting list). Reopening every element would clone ordinary boxes
/// a page never asked to duplicate.
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong",
    "tt", "u",
];

/// Attribute prefixes this builder can resolve. Anything else
/// (`inkscape:label`, `foo:bar`) names a namespace no element here records, so
/// the attribute is dropped instead of carried with a prefix that means
/// nothing downstream.
const KNOWN_PREFIXES: &[&str] = &["xlink", "xml", "xmlns"];

fn keep_attribute(name: &str) -> bool {
    match name.split_once(':') {
        Some((prefix, local)) => !local.is_empty() && KNOWN_PREFIXES.contains(&prefix),
        None => true,
    }
}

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
                    let t = self.doc.create_text(&text);
                    // Whitespace between rows stays in the table; real text
                    // cannot, so it goes in front of the table.
                    if text.trim().is_empty() {
                        let parent = self.current();
                        self.doc.append(parent, t);
                    } else if let Some((parent, table)) = self.table_foster_target() {
                        self.doc.insert_before(parent, t, Some(table));
                    } else {
                        let parent = self.current();
                        self.doc.append(parent, t);
                    }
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
        // A prefix this builder cannot resolve names a namespace it does not
        // record; drop the attribute rather than write a dead prefix.
        let attributes: Vec<(String, String)> = attributes
            .into_iter()
            .filter(|(k, _)| keep_attribute(k))
            .collect();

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

        // A paragraph cannot hold a block start; the spec closes it first.
        if CLOSES_P.contains(&name.as_str()) {
            self.close_open_paragraph();
        }

        let node = self.doc.create_element(&name);
        for (k, v) in attributes {
            self.doc.node_mut(node).attributes_mut().set(k, v);
        }
        // Content a table cannot hold is fostered in front of the table.
        let foster = if TABLE_CONTENT.contains(&name.as_str()) {
            None
        } else {
            self.table_foster_target()
        };
        match foster {
            Some((parent, table)) => self.doc.insert_before(parent, node, Some(table)),
            None => {
                let parent = self.current();
                self.doc.append(parent, node);
            }
        }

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
            // Adoption agency: a formatting element still open above the one
            // closed here is reopened after it, so `<b><i>x</b>y</i>` keeps
            // y italic instead of dropping the style with the popped stack.
            let reopen: Vec<(String, Vec<(String, String)>)> = if FORMATTING.contains(&name) {
                self.stack[pos + 1..]
                    .iter()
                    .filter_map(|&id| {
                        let node = self.doc.node(id);
                        let tag = node.tag()?;
                        if !FORMATTING.contains(&tag) {
                            return None;
                        }
                        let attrs = node
                            .attributes()
                            .iter()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect();
                        Some((tag.to_string(), attrs))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            self.stack.truncate(pos);
            for (tag, attrs) in reopen {
                let node = self.doc.create_element(&tag);
                for (k, v) in attrs {
                    self.doc.node_mut(node).attributes_mut().set(k, v);
                }
                let parent = self.current();
                self.doc.append(parent, node);
                self.stack.push(node);
            }
        }
        // Unmatched end tags are ignored.
    }

    /// Close the nearest open `<p>`, leaving its content in place. Called for a
    /// block start tag, which a paragraph cannot contain.
    fn close_open_paragraph(&mut self) {
        if let Some(pos) = self
            .stack
            .iter()
            .rposition(|&id| self.doc.node(id).tag() == Some("p"))
        {
            self.stack.truncate(pos);
        }
    }

    /// When the insertion point is a table (or one of its sections), where a
    /// fostered node goes: `(the table's parent, the table)`. `None` when the
    /// insertion point is not a table context.
    fn table_foster_target(&self) -> Option<(NodeId, NodeId)> {
        let current = self.current();
        let tag = self.doc.node(current).tag()?;
        if !matches!(tag, "table" | "thead" | "tbody" | "tfoot" | "tr") {
            return None;
        }
        let table = self
            .stack
            .iter()
            .rev()
            .copied()
            .find(|&id| self.doc.node(id).tag() == Some("table"))?;
        let parent = self.doc.node(table).parent()?;
        Some((parent, table))
    }
}