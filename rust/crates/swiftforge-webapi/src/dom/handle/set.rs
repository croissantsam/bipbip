//! Property writes on a DOM node wrapper, routed to a document.

use super::*;

impl DOMHandle {
    /// Set a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn set(&self, doc_key: usize, node: NodeId, key: &str, value: Value) -> bool {
        let dom = self.doc(doc_key);
        // A media element's own properties are its state, not attributes.
        if crate::media::element::is_media_key(key) {
            if let Some(done) = crate::media::element::set_property(&dom, node, key, &value) {
                return done;
            }
        }
        let mut d = dom.borrow_mut();
        match key {
            // Character data writes apply to the node itself when it *is* a
            // text/comment node (elements fall through to "replace all" below).
            "nodeValue" | "data" | "innerText" | "textContent"
                if matches!(d.node(node).kind(), NodeKind::Text | NodeKind::Comment) =>
            {
                d.node_mut(node).set_text(value.to_string());
                true
            }
            "textContent" | "innerText" => {
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                let t = d.create_text(&value.to_string());
                d.append(node, t);
                true
            }
            "id" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("id".into(), value.to_string());
                true
            }
            "className" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("class".into(), value.to_string());
                true
            }
            "value" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("value".into(), value.to_string());
                true
            }
            "checked" => {
                d.node_mut(node).attributes_mut().set(
                    "checked".into(),
                    if value.is_truthy() {
                        "true".into()
                    } else {
                        "false".into()
                    },
                );
                true
            }
            "innerHTML" => {
                let html = value.to_string();
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                set_inner_html(&mut d, node, &html);
                true
            }
            // Replacing an element rewrites the tree around it: the parsed nodes
            // take its place and the element itself is dropped. A parentless
            // node (the document element) cannot be replaced.
            "outerHTML" => {
                let html = value.to_string();
                if let Some(parent) = d.node(node).parent() {
                    let parsed = swiftforge_html::parse_fragment(&html);
                    let roots: Vec<NodeId> = find_by_tag_doc(&parsed, "body")
                        .map(|b| parsed.node(b).children().to_vec())
                        .unwrap_or_default();
                    let copies: Vec<NodeId> = roots
                        .iter()
                        .map(|&r| copy_node_to(&parsed, r, &mut d))
                        .collect();
                    for copy in copies {
                        d.insert_before(parent, copy, Some(node));
                    }
                    d.remove(node);
                }
                true
            }
            "cookie" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("cookie".into(), value.to_string());
                true
            }
            // `document.title = …` rewrites the `<title>` element (creating it
            // when the document has none).
            "title" if d.node(node).kind() == NodeKind::Document => {
                d.set_title(&value.to_string());
                true
            }
            _ => false,
        }
    }
}
