//! `document.implementation.createHTMLDocument(title)` — the inert document
//! jQuery parses HTML strings in.
//!
//! It is a real document in the shared registry (`<html><head>[<title>]</head>
//! <body>`), so `body.innerHTML = …` and `childNodes` work on it like on any
//! other document.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::Value;

use super::{wrap_node_keyed, DocRegistry};

/// Build the document, register it, and return its root as a wrapped node.
pub(crate) fn create_html_document(docs: &DocRegistry, title: &str) -> Value {
    let key = docs.borrow().len();
    let doc = Rc::new(RefCell::new(swiftforge_dom::Document::with_key(key)));
    docs.borrow_mut().push(doc.clone());
    {
        let mut d = doc.borrow_mut();
        let root = d.root();
        let html = d.create_element("html");
        let head = d.create_element("head");
        let body = d.create_element("body");
        d.append(root, html);
        d.append(html, head);
        d.append(html, body);
        if !title.is_empty() {
            let title_el = d.create_element("title");
            let text = d.create_text(title);
            d.append(title_el, text);
            d.append(head, title_el);
        }
    }
    let root = doc.borrow().root();
    wrap_node_keyed(&doc, key, root)
}
