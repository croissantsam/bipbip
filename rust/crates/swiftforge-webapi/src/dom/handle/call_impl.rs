//! The method bodies a DOM wrapper serves: one `match` on the method name,
//! shared by `call` and `call_static`.

use super::*;

impl DOMHandle {
    /// Internal call implementation shared by call and call_static.
    pub(crate) fn call_impl(
        mut d: std::cell::RefMut<'_, Document>,
        docs: &DocRegistry,
        canvases: &SharedCanvases,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        dom: SharedDom,
    ) -> swiftforge_js::Result<Value> {
        match method {
            "appendChild" => match args.first() {
                Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                    Some(c) => {
                        append_unwrapped(&mut d, node, c);
                        Ok(args.first().cloned().unwrap_or(Value::Null))
                    }
                    None => Ok(Value::Null),
                },
                None => Ok(Value::Null),
            },
            "insertBefore" => {
                let reference = args.get(1).and_then(unwrap_node);
                match args.first() {
                    Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                        Some(c) => {
                            insert_unwrapped_before(&mut d, node, c, reference);
                            Ok(args.first().cloned().unwrap_or(Value::Null))
                        }
                        None => Ok(Value::Null),
                    },
                    None => Ok(Value::Null),
                }
            }
            "removeChild" => {
                let child = args.first().and_then(unwrap_node);
                if let Some(c) = child {
                    d.remove(c);
                }
                Ok(args.first().cloned().unwrap_or(Value::Null))
            }
            "insertAdjacentHTML" => {
                let position = args.first().map(|v| v.to_string()).unwrap_or_default();
                let html = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let frag = swiftforge_html::parse_fragment(&html);
                let kids: Vec<NodeId> = match find_by_tag_doc(&frag, "body") {
                    Some(body) => frag.node(body).children().to_vec(),
                    None => frag.node(frag.root()).children().to_vec(),
                };
                match position.as_str() {
                    "beforebegin" => {
                        if let Some(parent) = d.node(node).parent() {
                            for k in kids {
                                let c = copy_node_to(&frag, k, &mut d);
                                d.insert_before(parent, c, Some(node));
                            }
                        }
                    }
                    "afterbegin" => {
                        let first = d.node(node).children().first().copied();
                        for k in kids {
                            let c = copy_node_to(&frag, k, &mut d);
                            d.insert_before(node, c, first);
                        }
                    }
                    "beforeend" => {
                        for k in kids {
                            let c = copy_node_to(&frag, k, &mut d);
                            d.append(node, c);
                        }
                    }
                    "afterend" => {
                        if let Some(parent) = d.node(node).parent() {
                            let sibs = d.node(parent).children().to_vec();
                            let next = sibs
                                .iter()
                                .position(|&c| c == node)
                                .and_then(|i| sibs.get(i + 1).copied());
                            for k in kids {
                                let c = copy_node_to(&frag, k, &mut d);
                                d.insert_before(parent, c, next);
                            }
                        }
                    }
                    _ => {}
                }
                Ok(Value::Undefined)
            }
            "remove" => {
                d.remove(node);
                Ok(Value::Undefined)
            }
            "append" => {
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    append_unwrapped(&mut d, node, id);
                }
                Ok(Value::Undefined)
            }
            "prepend" => {
                let first = d.node(node).children().first().copied();
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    insert_unwrapped_before(&mut d, node, id, first);
                }
                Ok(Value::Undefined)
            }
            "setAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                let val = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                d.node_mut(node).attributes_mut().set(name, val);
                Ok(Value::Undefined)
            }
            "getAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(match d.node(node).attributes().get(&name) {
                    Some(v) => Value::string(v),
                    None => Value::Null,
                })
            }
            "hasAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Bool(d.node(node).attributes().get(&name).is_some()))
            }
            // lit-html's template parser asks both before it walks attributes.
            "hasAttributes" => Ok(Value::Bool(!d.node(node).attributes().is_empty())),
            "getAttributeNames" => {
                let names: Vec<Value> = d
                    .node(node)
                    .attributes()
                    .iter()
                    .map(|(k, _)| Value::string(k.clone()))
                    .collect();
                Ok(Value::array(names))
            }
            "removeAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                d.node_mut(node).attributes_mut().remove(&name);
                Ok(Value::Undefined)
            }
            "replaceChildren" => {
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    append_unwrapped(&mut d, node, id);
                }
                Ok(Value::Undefined)
            }
            "replaceWith" => {
                if let Some(parent) = d.node(node).parent() {
                    let pos = d.node(parent).children().iter().position(|&c| c == node);
                    let refchild = pos.and_then(|p| d.node(parent).children().get(p).copied());
                    for a in &args {
                        let id = adopt_node(docs, doc_key, &mut *d, a);
                        insert_unwrapped_before(&mut d, parent, id, refchild);
                    }
                    d.remove(node);
                }
                Ok(Value::Undefined)
            }
            "cloneNode" => {
                let deep = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                let kind = d.node(node).kind();
                let cloned = match kind {
                    NodeKind::Element => {
                        let t = d.node(node).tag().unwrap_or("div").to_string();
                        let c = d.create_element(&t);
                        copy_attrs(&mut *d, node, c);
                        c
                    }
                    NodeKind::Text => {
                        let t = d.node(node).text().unwrap_or("").to_string();
                        d.create_text(&t)
                    }
                    NodeKind::Comment => {
                        let t = d
                            .node(node)
                            .comment_text()
                            .unwrap_or("")
                            .to_string();
                        d.create_comment(&t)
                    }
                    NodeKind::Document => d.root(),
                };
                if deep {
                    clone_children(&mut *d, node, cloned);
                }
                let key = doc_key;
                let dom2 = dom.clone();
                // can't wrap while borrowed; defer
                drop(d);
                return Ok(wrap_node_keyed(&dom2, key, cloned));
            }
            // document methods
            "getElementById" => {
                let id = args.first().map(|v| v.to_string()).unwrap_or_default();
                // A shadow root (and any element) looks up its own subtree. Only
                // the document searches from the document root; searching there
                // for a shadow root's id missed every part inside a shadow tree.
                let root = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let found = d.get_element_by_id(root, &id);
                let dom2 = dom.clone();
                drop(d);
                return Ok(match found {
                    Some(nid) => wrap_node_keyed(&dom2, doc_key, nid),
                    None => Value::Null,
                });
            }
            "querySelector" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                return Ok(m
                    .first()
                    .map(|&n| wrap_node_keyed(&dom2, doc_key, n))
                    .unwrap_or(Value::Null));
            }
            "querySelectorAll" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                if std::env::var("SF_DEBUG_QSA").is_ok() {
                    eprintln!("QSA sel={:?} matches={}", sel, m.len());
                }
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "getElementsByTagName" => {
                let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m: Vec<NodeId> = d
                    .descendants(scope)
                    .into_iter()
                    .filter(|&id| tag == "*" || d.node(id).tag() == Some(tag.as_str()))
                    .collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "createElement" => {
                let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_element(&tag);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createTextNode" => {
                let text = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_text(&text);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createDocumentFragment" => {
                let nid = d.create_element("#fragment");
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createComment" => {
                let text = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_comment(&text);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "hasFocus" => {
                // The page holds focus unless a frame's element took it (see
                // `dom::focus`).
                return Ok(Value::Bool(focus::has_focus(doc_key)));
            }
            "getContext" => {
                // Only a `<canvas>` has a context. "2d" is the full drawing
                // surface; "webgl" is the software subset in `swiftforge-canvas`.
                // Any other
                // type answers `null`, as a browser does for one it lacks.
                let tag = d.node(node).tag().unwrap_or("").to_string();
                if tag != "canvas" {
                    return Ok(Value::Null);
                }
                let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
                if kind != "2d" && kind != "webgl" && kind != "experimental-webgl" {
                    return Ok(Value::Null);
                }
                let canvas = wrap_node_keyed(&dom, doc_key, node);
                let slot = if kind == "2d" { "__ctx2d" } else { "__ctxwebgl" };
                // One context per element: a second `getContext("2d")` answers
                // the same object, as a browser does.
                if let Some(existing) = canvas.as_object().borrow().get(slot) {
                    return Ok(existing.clone());
                }
                let attr = |name: &str| {
                    d.node(node)
                        .attributes()
                        .get(name)
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| *v > 0.0)
                };
                let w = attr("width").unwrap_or(300.0) as u32;
                let h = attr("height").unwrap_or(150.0) as u32;
                let surface = canvases.borrow_mut().surface(doc_key, node, w, h);
                let ctx = if kind == "2d" {
                    swiftforge_canvas::context_2d(
                        canvas.clone(),
                        surface,
                        canvases.clone(),
                        std::rc::Rc::new(crate::dom::CanvasNodes::new(docs.clone())),
                    )
                } else {
                    swiftforge_canvas::context_webgl(canvas.clone(), surface)
                };
                canvas.as_object().borrow_mut().set(slot, ctx.clone());
                Ok(ctx)
            }
            "toDataURL" => {
                // The caller holds the document, so the size is read here and
                // passed in rather than borrowing `Document` a second time.
                let attr = |name: &str| {
                    d.node(node)
                        .attributes()
                        .get(name)
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| *v > 0.0)
                };
                let w = attr("width").unwrap_or(300.0) as u32;
                let h = attr("height").unwrap_or(150.0) as u32;
                let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::string(swiftforge_canvas::data_url(
                    canvases, doc_key, node, w, h, &kind,
                )))
            }
            "getBoundingClientRect" => {
                let rect = Value::object();
                for (k, v) in [
                    ("x", 0.0),
                    ("y", 0.0),
                    ("top", 0.0),
                    ("left", 0.0),
                    ("right", 0.0),
                    ("bottom", 0.0),
                    ("width", 0.0),
                    ("height", 0.0),
                ] {
                    rect.as_object().borrow_mut().set(k, Value::Number(v));
                }
                Ok(rect)
            }
            "focus" => Ok(Value::Undefined),
            "blur" => Ok(Value::Undefined),
            "click" => Ok(Value::Undefined),
            "getElementsByClassName" => {
                let class = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m: Vec<NodeId> = d
                    .descendants(scope)
                    .into_iter()
                    .filter(|&id| {
                        let cls = d.node(id).attributes().get("class").unwrap_or("");
                        cls.split_ascii_whitespace().any(|c| c == class)
                    })
                    .collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "matches" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let parsed = swiftforge_css::parse_selector(sel.trim());
                let matches = parsed
                    .map(|s| swiftforge_css::matches_selector(&d, &s, node))
                    .unwrap_or(false);
                Ok(Value::Bool(matches))
            }
            "closest" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let parsed = swiftforge_css::parse_selector(sel.trim());
                let mut current = Some(node);
                let mut result: Option<NodeId> = None;
                while let Some(cur) = current {
                    if let Some(ref s) = parsed {
                        if swiftforge_css::matches_selector(&d, s, cur) {
                            result = Some(cur);
                            break;
                        }
                    }
                    current = d.node(cur).parent();
                }
                let dom2 = dom.clone();
                drop(d);
                return Ok(result
                    .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                    .unwrap_or(Value::Null));
            }
            "contains" => {
                // A node of another document (or one left over from an earlier
                // page) is not in this tree.
                if args
                    .first()
                    .map(|a| unwrap_doc_key(a) != doc_key)
                    .unwrap_or(false)
                {
                    return Ok(Value::Bool(false));
                }
                let other = args.first().and_then(unwrap_node);
                if other.map(|o| (o.0 as usize) >= d.node_count()).unwrap_or(false) {
                    return Ok(Value::Bool(false));
                }
                let mut current = other;
                let mut result = false;
                while let Some(cur) = current {
                    if cur == node {
                        result = true;
                        break;
                    }
                    current = d.node(cur).parent();
                }
                Ok(Value::Bool(result))
            }
            "compareDocumentPosition" => {
                let other = args.first().and_then(unwrap_node);
                let mut position = 0u16;
                if let Some(other_node) = other {
                    if other_node == node {
                        position = 0;
                    } else {
                        // Check if other is ancestor of node
                        let mut current = Some(node);
                        let mut node_contains_other = false;
                        while let Some(cur) = current {
                            if cur == other_node {
                                node_contains_other = true;
                                break;
                            }
                            current = d.node(cur).parent();
                        }
                        if node_contains_other {
                            position |= 0x10; // DOCUMENT_POSITION_CONTAINED_BY
                            position |= 0x02; // DOCUMENT_POSITION_PRECEDING
                        } else {
                            // Check if node is ancestor of other
                            let mut current = Some(other_node);
                            let mut other_contains_node = false;
                            while let Some(cur) = current {
                                if cur == node {
                                    other_contains_node = true;
                                    break;
                                }
                                current = d.node(cur).parent();
                            }
                            if other_contains_node {
                                position |= 0x08; // DOCUMENT_POSITION_CONTAINS
                                position |= 0x04; // DOCUMENT_POSITION_FOLLOWING
                            } else {
                                // Disconnected or siblings - determine order
                                // For simplicity, assume disconnected
                                position |= 0x01; // DOCUMENT_POSITION_DISCONNECTED
                                                  // Try to determine preceding/following by tree order
                                let node_ancestors: Vec<NodeId> = {
                                    let mut v = Vec::new();
                                    let mut cur = Some(node);
                                    while let Some(c) = cur {
                                        v.push(c);
                                        cur = d.node(c).parent();
                                    }
                                    v
                                };
                                let other_ancestors: Vec<NodeId> = {
                                    let mut v = Vec::new();
                                    let mut cur = Some(other_node);
                                    while let Some(c) = cur {
                                        v.push(c);
                                        cur = d.node(c).parent();
                                    }
                                    v
                                };
                                // Find common ancestor
                                let mut common = None;
                                for &n in &node_ancestors {
                                    if other_ancestors.contains(&n) {
                                        common = Some(n);
                                        break;
                                    }
                                }
                                if let Some(common_ancestor) = common {
                                    // Get children of common ancestor in order
                                    let children = d.node(common_ancestor).children();
                                    let node_idx =
                                        children.iter().position(|&c| node_ancestors.contains(&c));
                                    let other_idx =
                                        children.iter().position(|&c| other_ancestors.contains(&c));
                                    if let (Some(ni), Some(oi)) = (node_idx, other_idx) {
                                        if ni < oi {
                                            position |= 0x02; // PRECEDING
                                        } else {
                                            position |= 0x04; // FOLLOWING
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    position |= 0x01; // DISCONNECTED
                }
                Ok(Value::Number(position as f64))
            }
            "createElementNS" => {
                let _ns = args.first().map(|v| v.to_string()).unwrap_or_default();
                let tag = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_element(&tag);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "replaceChild" => {
                let old_child = args.get(1).and_then(unwrap_node);
                if let Some(old_c) = old_child {
                    if let Some(parent) = d.node(old_c).parent() {
                        if let Some(new_c) = args
                            .first()
                            .and_then(|a| adopt_opt(docs, doc_key, &mut *d, a))
                        {
                            d.insert_before(parent, new_c, Some(old_c));
                            d.remove(old_c);
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            // Not a DOM method the host serves: a marker, so the interpreter
            // can try the node's JS member with the same name.
            _ => Err(swiftforge_js::Error::missing_member(format!(
                "Method '{}' not implemented",
                method
            ))),
        }
    }
}
