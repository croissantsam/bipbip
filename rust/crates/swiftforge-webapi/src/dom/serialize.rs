use super::*;

/// Set innerHTML: parse `html` as a fragment and rebuild children in `d`.
pub fn set_inner_html(d: &mut Document, node: NodeId, html: &str) {
    let frag = swiftforge_html::parse_fragment(html);
    if let Some(body) = find_by_tag_doc(&frag, "body") {
        let kids: Vec<NodeId> = frag.node(body).children().to_vec();
        for k in kids {
            copy_node(&frag, k, d, node);
        }
    }
}

/// Deep-copy `src_id` from `src` into `dst` appended to `dst_parent`.
pub fn copy_node(src: &Document, src_id: NodeId, dst: &mut Document, dst_parent: NodeId) {
    if matches!(src.node(src_id).kind(), NodeKind::Document) {
        let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
        for k in kids {
            copy_node(src, k, dst, dst_parent);
        }
        return;
    }
    let n = copy_node_to(src, src_id, dst);
    dst.append(dst_parent, n);
}

/// Deep-copy `src_id` from `src` into `dst`, returning the new root node
/// (not attached to any parent). Used by `insertAdjacentHTML`.
pub fn copy_node_to(src: &Document, src_id: NodeId, dst: &mut Document) -> NodeId {
    match src.node(src_id).kind() {
        NodeKind::Text => {
            let t = src.node(src_id).text().unwrap_or("").to_string();
            dst.create_text(&t)
        }
        NodeKind::Comment => {
            // Comment text lives in its own slot: `text()` is for text nodes,
            // and reading it here is what keeps a marker comment's payload.
            let t = src.node(src_id).comment_text().unwrap_or("").to_string();
            dst.create_comment(&t)
        }
        NodeKind::Document => {
            let n = dst.create_element("div");
            let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
            for k in kids {
                let c = copy_node_to(src, k, dst);
                dst.append(n, c);
            }
            n
        }
        NodeKind::Element => {
            let tag = src.node(src_id).tag().unwrap_or("div").to_string();
            let n = dst.create_element(&tag);
            let attrs: Vec<(String, String)> = src
                .node(src_id)
                .attributes()
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            for (k, v) in attrs {
                dst.node_mut(n).attributes_mut().set(k, v);
            }
            let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
            for k in kids {
                let c = copy_node_to(src, k, dst);
                dst.append(n, c);
            }
            n
        }
    }
}

pub(crate) fn find_by_tag_doc(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root())
        .into_iter()
        .find(|&id| d.node(id).tag() == Some(tag))
}

/// Serialize element children to HTML (simple).
pub(crate) fn inner_html(d: &Document, node: NodeId) -> String {
    let mut s = String::new();
    for &c in d.node(node).children() {
        serialize(d, c, &mut s);
    }
    s
}
/// document.cookie — stored per document node as a `cookie` attribute.
pub(crate) fn cookie(_d: &Document, node: NodeId) -> String {
    _d.node(node)
        .attributes()
        .get("cookie")
        .map(|v| v.to_string())
        .unwrap_or_default()
}
pub(crate) fn outer_html(d: &Document, node: NodeId) -> String {
    let mut s = String::new();
    serialize(d, node, &mut s);
    s
}
pub(crate) fn serialize(d: &Document, node: NodeId, out: &mut String) {
    match d.node(node).kind() {
        NodeKind::Text => out.push_str(d.node(node).text().unwrap_or("")),
        NodeKind::Comment => {
            out.push_str("<!--");
            out.push_str(d.node(node).text().unwrap_or(""));
            out.push_str("-->");
        }
        NodeKind::Document => {
            for &c in d.node(node).children() {
                serialize(d, c, out);
            }
        }
        NodeKind::Element => {
            let tag = d.node(node).tag().unwrap_or("");
            out.push('<');
            out.push_str(tag);
            for (k, v) in d
                .node(node)
                .attributes()
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
            {
                out.push(' ');
                out.push_str(&k);
                out.push_str("=\"");
                out.push_str(&v);
                out.push('"');
            }
            out.push('>');
            for &c in d.node(node).children() {
                serialize(d, c, out);
            }
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
        }
    }
}
