//! The lookups a DOM wrapper serves: queries, the canvas surface, the geometry
//! stubs and selector matching.
//!
//! Split out of `handle/calls.rs` by responsibility — nothing here changes the
//! document. The arms are the code `call_impl` used to hold inline.

use super::calls::{missing_method, Call};
use super::*;

/// `getElementById` and `querySelector`: the first match, or `null`.
pub(super) fn query_one(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        d,
        doc_key,
        node,
        args,
        dom,
        ..
    } = c;
    match method {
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
            Ok(match found {
                Some(nid) => wrap_node_keyed(&dom2, doc_key, nid),
                None => Value::Null,
            })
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
            Ok(m
                .first()
                .map(|&n| wrap_node_keyed(&dom2, doc_key, n))
                .unwrap_or(Value::Null))
        }
        _ => missing_method(method),
    }
}

/// `querySelectorAll`, `getElementsByTagName` and `getElementsByClassName`: every
/// match, wrapped in document order.
pub(super) fn query_many(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        d,
        doc_key,
        node,
        args,
        dom,
        ..
    } = c;
    match method {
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
            Ok(Value::array(
                m.into_iter()
                    .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                    .collect(),
            ))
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
            Ok(Value::array(
                m.into_iter()
                    .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                    .collect(),
            ))
        }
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
            Ok(Value::array(
                m.into_iter()
                    .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                    .collect(),
            ))
        }
        _ => missing_method(method),
    }
}

/// `getContext` and `toDataURL`: the drawing surface the canvas crate owns.
pub(super) fn canvas(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        d,
        docs,
        canvases,
        doc_key,
        node,
        args,
        dom,
    } = c;
    match method {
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
            // 0 is the 2D context, 1 WebGL 1, 2 WebGL 2. A canvas answers one
            // kind of WebGL context only, as a browser does; the kind it
            // answered is stamped on the object as `__glkind`.
            // 3 is WebGPU, which is not a WebGL context but obeys the same
            // one-kind rule.
            let gl_kind: u8 = match kind.as_str() {
                "2d" => 0,
                "webgl" | "experimental-webgl" => 1,
                "webgl2" => 2,
                "webgpu" => 3,
                _ => return Ok(Value::Null),
            };
            let canvas = wrap_node_keyed(&dom, doc_key, node);
            let slot = match gl_kind {
                0 => "__ctx2d",
                3 => "__ctxgpu",
                _ => "__ctxwebgl",
            };
            // A canvas carries one drawing API: one that already has the other
            // family answers `null`, as a browser does.
            let other = match gl_kind {
                3 => Some("__ctxwebgl"),
                1 | 2 => Some("__ctxgpu"),
                _ => None,
            };
            if let Some(other) = other {
                if canvas.as_object().borrow().get(other).is_some() {
                    return Ok(Value::Null);
                }
            }
            // One context per element: a second `getContext("2d")` answers
            // the same object, as a browser does.
            if let Some(existing) = canvas.as_object().borrow().get(slot) {
                let same = gl_kind == 0
                    || existing
                        .as_object()
                        .borrow()
                        .get("__glkind")
                        .is_some_and(|v| v.to_number() as u8 == gl_kind);
                return Ok(if same { existing.clone() } else { Value::Null });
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
            // The second argument is the attribute map: `antialias` turns the
            // edge coverage on or off, and it is on by default with no
            // argument at all.
            let options = args.get(1).cloned().unwrap_or(Value::Undefined);
            let nodes = std::rc::Rc::new(crate::dom::CanvasNodes::new(docs.clone()));
            let ctx = match gl_kind {
                0 => swiftforge_canvas::context_2d(
                    canvas.clone(),
                    surface,
                    canvases.clone(),
                    nodes,
                ),
                2 => swiftforge_canvas::context_webgl2(
                    canvas.clone(),
                    surface,
                    canvases.clone(),
                    nodes,
                    &options,
                ),
                3 => crate::webgpu::context(surface),
                _ => swiftforge_canvas::context_webgl(
                    canvas.clone(),
                    surface,
                    canvases.clone(),
                    nodes,
                    &options,
                ),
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
        _ => missing_method(method),
    }
}

/// The no-op geometry surface: a box, and focus/blur/click that answer nothing.
pub(super) fn geometry(_c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    match method {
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
        _ => missing_method(method),
    }
}

/// `matches`, `closest` and `contains`: this node against a selector or another
/// node.
pub(super) fn selectors(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        d,
        doc_key,
        node,
        args,
        dom,
        ..
    } = c;
    match method {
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
            Ok(result
                .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                .unwrap_or(Value::Null))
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
        _ => missing_method(method),
    }
}

/// `compareDocumentPosition`: where the other node sits relative to this one.
pub(super) fn compare_position(c: Call<'_>) -> swiftforge_js::Result<Value> {
    let Call { d, node, args, .. } = c;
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
                        let node_idx = children.iter().position(|&c| node_ancestors.contains(&c));
                        let other_idx = children.iter().position(|&c| other_ancestors.contains(&c));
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
