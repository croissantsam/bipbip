use super::*;

/// A detached copy of a node subtree. Used to move nodes across documents:
/// `NodeId`s are arena indices, so they are only meaningful inside the
/// document that allocated them.
#[derive(Clone)]
pub(crate) struct NodeSnapshot {
    tag: Option<String>,
    text: Option<String>,
    comment: Option<String>,
    attrs: Vec<(String, String)>,
    children: Vec<NodeSnapshot>,
}

/// Capture `id`'s subtree (and attributes) for replay into another document.
pub(crate) fn snapshot_node(d: &Document, id: NodeId) -> NodeSnapshot {
    let n = d.node(id);
    let attrs = n
        .attributes()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let children = n.children().iter().map(|&c| snapshot_node(d, c)).collect();
    NodeSnapshot {
        tag: n.tag().map(|t| t.to_string()),
        text: n.text().map(|t| t.to_string()),
        // `text()` is the text-node slot; a comment keeps its payload in the
        // comment slot, and reading it there is what stops a comment from
        // being rebuilt as an empty `#fragment` element.
        comment: n.comment_text().map(|t| t.to_string()),
        attrs,
        children,
    }
}

/// Materialise `s` into `d` as a detached subtree rooted at a new node.
pub(crate) fn build_detached(d: &mut Document, s: NodeSnapshot) -> NodeId {
    let id = if let Some(tag) = s.tag {
        let id = d.create_element(&tag);
        for (k, v) in s.attrs {
            d.node_mut(id).attributes_mut().set(k, v);
        }
        id
    } else if let Some(text) = s.text {
        d.create_text(&text)
    } else if let Some(text) = s.comment {
        d.create_comment(&text)
    } else {
        d.create_element("#fragment")
    };
    for c in s.children {
        let child = build_detached(d, c);
        d.append(id, child);
    }
    id
}

/// Materialise `s` into `d` under `parent`.
pub(crate) fn build_snapshot(d: &mut Document, s: NodeSnapshot, parent: NodeId) {
    let id = build_detached(d, s);
    d.append(parent, id);
}

/// Adopt `a` into the document `target_key` as a node, if it is a node.
///
/// Same-document nodes are returned as-is (the caller inserts them);
/// cross-document nodes are deep-copied out of their source document, because
/// `NodeId`s cannot be reused across arena documents. Returns `None` for
/// non-node arguments.
pub(crate) fn adopt_opt(
    docs: &DocRegistry,
    target_key: usize,
    d: &mut Document,
    a: &Value,
) -> Option<NodeId> {
    let c = unwrap_node(a)?;
    if unwrap_doc_key(a) == target_key {
        return Some(c);
    }
    let src = docs.borrow().get(unwrap_doc_key(a)).cloned();
    if let Some(src) = src {
        if src.borrow().doc_key == target_key {
            return Some(c);
        }
        let snap = snapshot_node(&src.borrow(), c);
        src.borrow_mut().remove(c);
        return Some(build_detached(d, snap));
    }
    None
}

/// Like [`adopt_opt`], but turns non-node arguments into text nodes (used by
/// the `append`/`prepend`/`replaceChildren`/`replaceWith` family, which
/// accept strings).
pub(crate) fn adopt_node(
    docs: &DocRegistry,
    target_key: usize,
    d: &mut Document,
    a: &Value,
) -> NodeId {
    match adopt_opt(docs, target_key, d, a) {
        Some(id) => id,
        None => d.create_text(&a.to_string()),
    }
}

pub(crate) fn camelize(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '-' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn attr(d: &Document, node: NodeId, name: &str) -> String {
    d.node(node)
        .attributes()
        .get(name)
        .unwrap_or("")
        .to_string()
}

pub(crate) fn copy_attrs(d: &mut Document, from: NodeId, to: NodeId) {
    let attrs: Vec<(String, String)> = d
        .node(from)
        .attributes()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    for (k, v) in attrs {
        d.node_mut(to).attributes_mut().set(k, v);
    }
}

pub(crate) fn clone_children(d: &mut Document, from: NodeId, to: NodeId) {
    let children: Vec<NodeId> = d.node(from).children().to_vec();
    for c in children {
        let kind = d.node(c).kind();
        let newc = match kind {
            NodeKind::Element => {
                let t = d.node(c).tag().unwrap_or("div").to_string();
                let nc = d.create_element(&t);
                copy_attrs(d, c, nc);
                nc
            }
            NodeKind::Text => {
                let t = d.node(c).text().unwrap_or("").to_string();
                d.create_text(&t)
            }
            NodeKind::Comment => {
                let t = d
                    .node(c)
                    .comment_text()
                    .unwrap_or("")
                    .to_string();
                d.create_comment(&t)
            }
            NodeKind::Document => continue,
        };
        d.append(to, newc);
        clone_children(d, c, newc);
    }
}
