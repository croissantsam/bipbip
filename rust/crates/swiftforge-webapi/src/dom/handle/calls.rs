//! The method bodies a DOM wrapper serves, grouped by family.
//!
//! `call_impl` used to be one 575-line `match`; it now builds one [`Call`] and
//! `dispatch` sends it to the family that names the method — the writes here,
//! the lookups in `calls_read`. The arms are the same code, moved: no name, no
//! order and no answer changed.

use super::*;

use super::calls_read;

/// One call being served: the document borrow, the registries it resolves
/// against, and the wrapper's own identity.
///
/// The borrow is owned rather than taken by reference so a family that answers
/// a node can drop it before it borrows the document again to wrap that node —
/// the same deferral the arms did inline with `drop(d)`.
pub(super) struct Call<'a> {
    pub d: std::cell::RefMut<'a, Document>,
    pub docs: &'a DocRegistry,
    pub canvases: &'a SharedCanvases,
    pub doc_key: usize,
    pub node: NodeId,
    pub args: Vec<Value>,
    pub dom: SharedDom,
}

/// Serve `method` on this node.
///
/// A name no family owns is not a DOM method the host serves: it answers a
/// marker error, so the interpreter can try the node's JS member of the same
/// name.
pub(super) fn dispatch(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    match method {
        "appendChild" | "insertBefore" | "append" | "prepend" => insert_child(c, method),
        "removeChild" | "remove" | "replaceChildren" | "replaceWith" | "replaceChild" => {
            replace_child(c, method)
        }
        "insertAdjacentHTML" => insert_adjacent_html(c),
        "cloneNode" => clone_node(c),
        "setAttribute" | "getAttribute" | "hasAttribute" | "hasAttributes"
        | "getAttributeNames" | "removeAttribute" => attributes(c, method),
        "createElement" | "createTextNode" | "createDocumentFragment" | "createComment"
        | "createElementNS" => create(c, method),
        "getElementById" | "querySelector" => calls_read::query_one(c, method),
        "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" => {
            calls_read::query_many(c, method)
        }
        "getContext" | "toDataURL" => calls_read::canvas(c, method),
        "getBoundingClientRect" | "focus" | "blur" | "click" => calls_read::geometry(c, method),
        "matches" | "closest" | "contains" => calls_read::selectors(c, method),
        "compareDocumentPosition" => calls_read::compare_position(c),
        "setSelectionRange" => set_selection_range(c),
        "hasFocus" => Ok(Value::Bool(focus::has_focus(c.doc_key))),
        "showModal" | "show" | "close" => dialog(c, method),
        _ => missing_method(method),
    }
}

/// `HTMLDialogElement.showModal()`, `show()` and `close()`.
///
/// The dialog's `open` attribute is what the cascade sees (`dialog:not([open])`
/// paints nothing). `showModal()` also records the element as the document's
/// modal dialog, which is what puts its box in the top layer; `close()` drops
/// that record when it names this dialog. `show()` opens a dialog in flow and
/// leaves the top layer alone: showing a second dialog must not unseat the
/// modal one, which only a `close()` on it may do.
fn dialog(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        doc_key,
        node,
        ..
    } = c;
    if d.node(node).tag() != Some("dialog") {
        return Ok(Value::Undefined);
    }
    match method {
        "showModal" | "show" => {
            d.node_mut(node)
                .attributes_mut()
                .set("open".into(), String::new());
            if method == "showModal" {
                dialog::set(doc_key, node);
            }
            // A browser moves focus into the dialog it opens, so a key reaches
            // it without a click. The dialog itself takes it.
            focus::set_focused(doc_key, Some(node));
        }
        "close" => {
            d.node_mut(node).attributes_mut().remove("open");
            dialog::close(doc_key, node);
        }
        _ => {}
    }
    Ok(Value::Undefined)
}

/// `appendChild`, `insertBefore`, `append` and `prepend`: the children that
/// join this node.
fn insert_child(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        docs,
        doc_key,
        node,
        args,
        ..
    } = c;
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
        _ => missing_method(method),
    }
}

/// `removeChild`, `remove`, `replaceChildren`, `replaceWith` and `replaceChild`:
/// the children that leave this node.
fn replace_child(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        docs,
        doc_key,
        node,
        args,
        ..
    } = c;
    match method {
        "removeChild" => {
            let child = args.first().and_then(unwrap_node);
            if let Some(c) = child {
                d.remove(c);
            }
            Ok(args.first().cloned().unwrap_or(Value::Null))
        }
        "remove" => {
            d.remove(node);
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
        _ => missing_method(method),
    }
}

/// `insertAdjacentHTML`: parse a fragment and place its children at one of the
/// four positions around this node.
fn insert_adjacent_html(c: Call<'_>) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        node,
        args,
        ..
    } = c;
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

/// `cloneNode`: a shallow or deep copy, wrapped after the borrow is dropped.
fn clone_node(c: Call<'_>) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        doc_key,
        node,
        args,
        dom,
        ..
    } = c;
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
            let t = d.node(node).comment_text().unwrap_or("").to_string();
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
    Ok(wrap_node_keyed(&dom2, key, cloned))
}

/// The attribute methods: `setAttribute` and the readers around it.
fn attributes(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        mut d, node, args, ..
    } = c;
    match method {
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
        _ => missing_method(method),
    }
}

/// `setSelectionRange(start, end, direction)`: a text control's own selection,
/// in UTF-16 offsets into its value.
fn set_selection_range(c: Call<'_>) -> swiftforge_js::Result<Value> {
    let Call {
        d, doc_key, node, args, ..
    } = c;
    if !swiftforge_editing::is_text_control(&d, node) {
        return missing_method("setSelectionRange");
    }
    let offset = |value: Option<&Value>| match value {
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as usize,
        _ => 0,
    };
    let text = swiftforge_editing::control_value(&d, node);
    let len = swiftforge_editing::utf16_len(&text);
    let direction = args
        .get(2)
        .map(|v| v.to_string())
        .unwrap_or_else(|| "none".to_string());
    swiftforge_editing::set_control_selection(
        doc_key,
        node,
        offset(args.first()),
        offset(args.get(1)),
        &direction,
        len,
    );
    Ok(Value::Undefined)
}

/// The `create*` methods, which answer a fresh node wrapped for this document.
fn create(c: Call<'_>, method: &str) -> swiftforge_js::Result<Value> {
    let Call {
        mut d,
        doc_key,
        args,
        dom,
        ..
    } = c;
    match method {
        "createElement" => {
            let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
            let nid = d.create_element(&tag);
            let dom2 = dom.clone();
            drop(d);
            Ok(wrap_node_keyed(&dom2, doc_key, nid))
        }
        "createTextNode" => {
            let text = args.first().map(|v| v.to_string()).unwrap_or_default();
            let nid = d.create_text(&text);
            let dom2 = dom.clone();
            drop(d);
            Ok(wrap_node_keyed(&dom2, doc_key, nid))
        }
        "createDocumentFragment" => {
            let nid = d.create_element("#fragment");
            let dom2 = dom.clone();
            drop(d);
            Ok(wrap_node_keyed(&dom2, doc_key, nid))
        }
        "createComment" => {
            let text = args.first().map(|v| v.to_string()).unwrap_or_default();
            let nid = d.create_comment(&text);
            let dom2 = dom.clone();
            drop(d);
            Ok(wrap_node_keyed(&dom2, doc_key, nid))
        }
        "createElementNS" => {
            let _ns = args.first().map(|v| v.to_string()).unwrap_or_default();
            let tag = args.get(1).map(|v| v.to_string()).unwrap_or_default();
            let nid = d.create_element(&tag);
            let dom2 = dom.clone();
            drop(d);
            Ok(wrap_node_keyed(&dom2, doc_key, nid))
        }
        _ => missing_method(method),
    }
}

/// The answer for a name no family owns: a marker, so the interpreter can try
/// the node's JS member with the same name.
pub(super) fn missing_method(method: &str) -> swiftforge_js::Result<Value> {
    Err(swiftforge_js::Error::missing_member(format!(
        "Method '{}' not implemented",
        method
    )))
}
