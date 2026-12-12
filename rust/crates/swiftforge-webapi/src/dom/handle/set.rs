//! Property writes on a DOM node wrapper, routed to a document.

use super::*;

impl DOMHandle {
    /// Set a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn set(&self, doc_key: usize, node: NodeId, key: &str, value: Value) -> bool {
        let dom = self.doc(doc_key);
        // `video.srcObject = mediaStream | null` is the capture family: the
        // element plays the stream's pictures, not a URL.
        if key == "srcObject" {
            if let Some(done) = crate::capture::set_src_object(&dom, node, &value) {
                return done;
            }
        }
        // A media element's own properties are its state, not attributes.
        if swiftforge_media::is_media_key(key) {
            if let Some(done) = swiftforge_media::set_property(&dom, node, key, &value) {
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
                swiftforge_editing::set_control_value(&mut d, node, &value.to_string());
                if swiftforge_editing::is_text_control(&d, node) {
                    let len = swiftforge_editing::utf16_len(&swiftforge_editing::control_value(&d, node));
                    swiftforge_editing::value_replaced(doc_key, node, len);
                }
                true
            }
            // A text control's own selection: two UTF-16 offsets into its value.
            "selectionStart" | "selectionEnd" => {
                if !swiftforge_editing::is_text_control(&d, node) {
                    return false;
                }
                let text = swiftforge_editing::control_value(&d, node);
                let len = swiftforge_editing::utf16_len(&text);
                let (mut start, mut end, direction) =
                    swiftforge_editing::control_selection(doc_key, node, len);
                let Some(asked) = offset_number(&value) else {
                    return true;
                };
                if key == "selectionStart" {
                    start = asked.min(len);
                    if end < start {
                        end = start;
                    }
                } else {
                    end = asked.min(len);
                    if start > end {
                        start = end;
                    }
                }
                swiftforge_editing::set_control_selection(
                    doc_key, node, start, end, direction, len,
                );
                true
            }
            "selectionDirection" => {
                if !swiftforge_editing::is_text_control(&d, node) {
                    return false;
                }
                let text = swiftforge_editing::control_value(&d, node);
                let len = swiftforge_editing::utf16_len(&text);
                let (start, end, _) = swiftforge_editing::control_selection(doc_key, node, len);
                swiftforge_editing::set_control_selection(
                    doc_key,
                    node,
                    start,
                    end,
                    &value.to_string(),
                    len,
                );
                true
            }
            // `dialog.open = true` shows it in flow; only `showModal()` makes
            // it a modal dialog in the top layer.
            "open" if d.node(node).tag() == Some("dialog") => {
                if value.is_truthy() {
                    d.node_mut(node)
                        .attributes_mut()
                        .set("open".into(), String::new());
                } else {
                    d.node_mut(node).attributes_mut().remove("open");
                    crate::dom::dialog::close(doc_key, node);
                }
                true
            }
            // `popover` reflects its attribute; `null` removes it, and the
            // empty string is the `auto` keyword.
            "popover" if d.node(node).kind() == NodeKind::Element => {
                if matches!(value, Value::Null) {
                    d.node_mut(node).attributes_mut().remove("popover");
                } else {
                    d.node_mut(node)
                        .attributes_mut()
                        .set("popover".into(), value.to_string());
                }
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

/// A non-negative whole number, the only kind an offset write accepts; a write
/// with anything else changes no selection.
fn offset_number(value: &Value) -> Option<usize> {
    match value {
        Value::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as usize),
        _ => None,
    }
}
