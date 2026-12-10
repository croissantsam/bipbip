use super::super::*;
use super::pump::{tree_next, tree_prev};

pub(super) fn call_method(
    ctx: &WebContext,
    this: &Value,
    method: &str,
    args: Vec<Value>,
) -> Option<swiftforge_js::Result<Value>> {
        let node = unwrap_node(this)?;
        let doc_key = unwrap_doc_key(this);
        if !crate::dom::node_in_range(&ctx.dom_handle, doc_key, node) {
            return None;
        }

        // `Element.removeAttributeNode` / `setAttributeNode`: the `Attr`
        // calls that read the map `element.attributes` builds.
        if let Some(done) =
            crate::dom::attr_node::dispatch(&ctx.dom_handle, doc_key, node, method, &args)
        {
            return Some(done);
        }

        // `document.createRange()` and `document.getSelection()`: the range is
        // built here (it reads the same DOM), and the selection is the one the
        // state keeps so `window.getSelection()` returns the same object.
        if method == "createRange" || method == "getSelection" {
            let is_doc = ctx.dom_handle.doc(doc_key).borrow().node(node).kind()
                == swiftforge_dom::NodeKind::Document;
            if is_doc {
                if method == "createRange" {
                    let handle = ctx.dom_handle.clone();
                    return Some(Ok(crate::selection::create_range(&handle, doc_key)));
                }
                return Some(Ok(crate::selection::current_selection(
                    &ctx.dom_handle,
                    &ctx.state,
                    doc_key,
                )));
            }
        }

        // `form.submit()`: encode the form and ask the embedder to load it.
        if method == "submit" {
            let dom = ctx.dom_handle.doc(doc_key);
            let is_form = dom.borrow().node(node).tag() == Some("form");
            if is_form {
                crate::forms::submit(&dom, &ctx.state, node);
                return Some(Ok(Value::Undefined));
            }
        }

        if method == "addEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
            let opts = listener_options(args.get(2));
            ctx.add_handler(doc_key, node, event_type, cb, opts);
            return Some(Ok(Value::Undefined));
        }
        if method == "removeEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned();
            // Only `capture` identifies a registration: `once`/`passive` are
            // not part of it, so a listener is removed by phase and callback.
            let capture = listener_options(args.get(2)).capture;
            let mut handlers = ctx.state.handlers.borrow_mut();
            handlers.retain(|h| {
                let same = h.doc_key == doc_key
                    && h.node == node
                    && h.event_type == event_type
                    && h.capture == capture;
                match &cb {
                    Some(c) => !(same && values_match(c, &h.callback)),
                    None => !same,
                }
            });
            return Some(Ok(Value::Undefined));
        }

        // document.createEvent
        if method == "createEvent" {
            // The argument names the interface to build ("Event",
            // "CustomEvent", "KeyboardEvent", "MouseEvents", …); the object
            // answers the legacy initialiser of that interface.
            let requested = args.first().map(|v| v.to_string()).unwrap_or_default();
            let class = match requested.to_ascii_lowercase().trim_end_matches('s') {
                "customevent" => "CustomEvent",
                "keyboardevent" => "KeyboardEvent",
                "mouseevent" => "MouseEvent",
                _ => "Event",
            };
            let ev = make_event("", &Value::Undefined, class);
            return Some(Ok(ev));
        }
        // document.elementFromPoint
        if method == "elementFromPoint" {
            return Some(Ok(Value::Null));
        }
        if method == "createTreeWalker" {
            let root_val = args.first().cloned().unwrap_or(Value::Null);
            let filter = args.get(2).cloned().unwrap_or(Value::Undefined);
            let dom = ctx.dom_handle.doc(doc_key);
            // `whatToShow` is a bitmask (1 = elements, 4 = text, 128 = comment;
            // 8 is a processing instruction). Lit's template parser walks with
            // 129 (elements and comments), and its child markers are comments.
            let whats = args.get(1).map(|v| v.to_number()).unwrap_or(1.0) as u32;
            let walker = Value::object();
            if let Value::Object(o) = &walker {
                o.borrow_mut().set("currentNode", root_val.clone());
                o.borrow_mut().set("root", root_val.clone());
                o.borrow_mut().set("whatToShow", Value::Number(whats as f64));
                // The walk is live: a caller may move `currentNode` to a node in
                // another tree (lit-html points it at a detached template's
                // content), and the next node is then found from there.
                let dom_next = dom.clone();
                let filter_next = filter.clone();
                o.borrow_mut().set(
                    "nextNode",
                    Value::Function(Rc::new(Function::Native(Box::new(move |it, this, _a| {
                        let cur = match &this {
                            Value::Object(o) => o
                                .borrow()
                                .get("currentNode")
                                .cloned()
                                .unwrap_or(Value::Null),
                            _ => Value::Null,
                        };
                        let start = match crate::dom::unwrap_node(&cur) {
                            Some(id) => id,
                            None => return Ok(Value::Null),
                        };
                        // The walk stops at the top of the tree `currentNode`
                        // lives in, and never yields one of its ancestors.
                        let mut ancestors: Vec<NodeId> = Vec::new();
                        {
                            let d = dom_next.borrow();
                            let mut n = d.node(start).parent();
                            while let Some(p) = n {
                                ancestors.push(p);
                                n = d.node(p).parent();
                            }
                        }
                        let mut id = start;
                        loop {
                            let next = {
                                let d = dom_next.borrow();
                                tree_next(&d, id)
                            };
                            let Some(next) = next else {
                                if let Value::Object(o) = &this {
                                    o.borrow_mut().set("currentNode", Value::Null);
                                }
                                return Ok(Value::Null);
                            };
                            id = next;
                            if ancestors.contains(&id) {
                                // Climbed past the end of this tree.
                                if let Value::Object(o) = &this {
                                    o.borrow_mut().set("currentNode", Value::Null);
                                }
                                return Ok(Value::Null);
                            }
                            let visible = {
                                let d = dom_next.borrow();
                                match d.node(id).kind() {
                                    swiftforge_dom::NodeKind::Element => whats & 1 != 0,
                                    swiftforge_dom::NodeKind::Text => whats & 4 != 0,
                                    swiftforge_dom::NodeKind::Comment => whats & 128 != 0,
                                    _ => true,
                                }
                            };
                            if !visible {
                                continue;
                            }
                            let node = wrap_node_keyed(&dom_next, doc_key, id);
                            let accept = if matches!(filter_next, Value::Undefined | Value::Null) {
                                true
                            } else {
                                match it.invoke(Value::Undefined, filter_next.clone(), vec![node.clone()]) {
                                    Ok(v) => v.is_truthy(),
                                    Err(_) => true,
                                }
                            };
                            if accept {
                                if let Value::Object(o) = &this {
                                    o.borrow_mut().set("currentNode", node.clone());
                                }
                                return Ok(node);
                            }
                        }
                    })))),
                );
                let dom_prev = dom.clone();
                let filter_prev = filter;
                o.borrow_mut().set(
                    "previousNode",
                    Value::Function(Rc::new(Function::Native(Box::new(move |it, this, _a| {
                        let cur = match &this {
                            Value::Object(o) => o
                                .borrow()
                                .get("currentNode")
                                .cloned()
                                .unwrap_or(Value::Null),
                            _ => Value::Null,
                        };
                        let mut id = match crate::dom::unwrap_node(&cur) {
                            Some(id) => id,
                            None => return Ok(Value::Null),
                        };
                        // Stepping back stops at the top of the tree: an
                        // ancestor of the current node is not "previous", it is
                        // where the walk came from. `currentNode` then stays on
                        // the node it was, as the specification says.
                        let mut ancestors: Vec<NodeId> = Vec::new();
                        {
                            let d = dom_prev.borrow();
                            let mut n = d.node(id).parent();
                            while let Some(p) = n {
                                ancestors.push(p);
                                n = d.node(p).parent();
                            }
                        }
                        loop {
                            let prev = {
                                let d = dom_prev.borrow();
                                tree_prev(&d, id)
                            };
                            let Some(prev) = prev else {
                                return Ok(Value::Null);
                            };
                            id = prev;
                            if ancestors.contains(&id) {
                                return Ok(Value::Null);
                            }
                            let visible = {
                                let d = dom_prev.borrow();
                                match d.node(id).kind() {
                                    swiftforge_dom::NodeKind::Element => whats & 1 != 0,
                                    swiftforge_dom::NodeKind::Text => whats & 4 != 0,
                                    swiftforge_dom::NodeKind::Comment => whats & 128 != 0,
                                    _ => true,
                                }
                            };
                            if !visible {
                                continue;
                            }
                            let node = wrap_node_keyed(&dom_prev, doc_key, id);
                            let accept = if matches!(filter_prev, Value::Undefined | Value::Null) {
                                true
                            } else {
                                match it.invoke(Value::Undefined, filter_prev.clone(), vec![node.clone()]) {
                                    Ok(v) => v.is_truthy(),
                                    Err(_) => true,
                                }
                            };
                            if accept {
                                if let Value::Object(o) = &this {
                                    o.borrow_mut().set("currentNode", node.clone());
                                }
                                return Ok(node);
                            }
                        }
                    })))),
                );
            }
            return Some(Ok(walker));
        }
        if method == "importNode" {
            let src_id = args.first().and_then(crate::dom::unwrap_node);
            let src_key = args
                .first()
                .map(crate::dom::unwrap_doc_key)
                .unwrap_or(doc_key);
            // `importNode` returns a detached copy of the node itself (attributes
            // and subtree included), not a fragment of its children.
            if let Some(sid) = src_id {
                let snap = {
                    let src = ctx.dom_handle.doc(src_key);
                    let d = src.borrow();
                    snapshot_node(&d, sid)
                };
                let dom = ctx.dom_handle.doc(doc_key);
                let copy = {
                    let mut dst = dom.borrow_mut();
                    build_detached(&mut dst, snap)
                };
                return Some(Ok(wrap_node_keyed(&dom, doc_key, copy)));
            }
            return Some(Ok(Value::Null));
        }
        if method == "attachShadow" {
            let dom = ctx.dom_handle.doc(doc_key);
            let nid = dom.borrow_mut().create_element("#shadow-root");
            dom.borrow_mut().append(node, nid);
            let shadow = wrap_node_keyed(&dom, doc_key, nid);
            ctx.state
                .shadow_roots
                .borrow_mut()
                .insert((doc_key, node), shadow.clone());
            return Some(Ok(shadow));
        }
        // click / focus: dispatch a 'click'/'focus' event then noop. click on checkbox toggles.
        if method == "click" {
            // toggle checkbox `checked`
            let dom = ctx.dom_handle.doc(doc_key);
            let tag = dom.borrow().node(node).tag().unwrap_or("").to_string();
            let ty = dom
                .borrow()
                .node(node)
                .attributes()
                .get("type")
                .unwrap_or("")
                .to_string();
            if tag == "input" && ty == "checkbox" {
                // real checkbox `checked` property vs attribute; track via attribute
                let checked_attr = dom
                    .borrow()
                    .node(node)
                    .attributes()
                    .get("checked")
                    .map(|s| s.to_string());
                let currently = checked_attr.as_deref() == Some("true");
                let newval = !currently;
                dom.borrow_mut().node_mut(node).attributes_mut().set(
                    "checked".into(),
                    if newval {
                        "true".into()
                    } else {
                        "false".into()
                    },
                );
            }
            return Some(Ok(Value::Undefined));
        }
        if method == "focus" || method == "blur" {
            // `document.activeElement` and `document.hasFocus()` read this; a
            // browser moves focus to the element the call names.
            crate::dom::focus::set_focused(
                doc_key,
                if method == "focus" { Some(node) } else { None },
            );
            return Some(Ok(Value::Undefined));
        }

        let is_attr = matches!(
            method,
            "setAttribute" | "removeAttribute" | "setAttributeNS" | "removeAttributeNS"
        );
        let is_child = matches!(
            method,
            "appendChild"
                | "removeChild"
                | "insertBefore"
                | "replaceChild"
                | "remove"
                | "append"
                | "prepend"
                | "replaceChildren"
                | "replaceWith"
        );
        let mutating = is_attr || is_child;
        // A child-list call may have inserted a custom element that no
        // `createElement` upgraded (Lit's renders build their children this
        // way). The host settles them once the current microtask queue drains.
        if is_child {
            ctx.state.upgrade_pending.set(true);
        }

        // ---- snapshot the state the record must describe *before* mutating ----
        let (parent_before, kids_before) = {
            let dom = ctx.dom_handle.doc(doc_key);
            let d = dom.borrow();
            (
                d.node(node).parent(),
                if is_child {
                    d.node(node).children().to_vec()
                } else {
                    Vec::new()
                },
            )
        };
        let pre_old_value = if is_attr {
            let attr_name = attribute_name_of(method, &args);
            let dom = ctx.dom_handle.doc(doc_key);
            let d = dom.borrow();
            d.node(node)
                .attributes()
                .get(&attr_name)
                .map(|s| Value::string(s.to_string()))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };

        // A record is only queued when the DOM actually changes.
        let changed = if !is_attr {
            true
        } else if matches!(method, "removeAttribute" | "removeAttributeNS") {
            !matches!(pre_old_value, Value::Null)
        } else {
            let new_value = args
                .get(attribute_value_index(method))
                .cloned()
                .unwrap_or(Value::Undefined);
            match &pre_old_value {
                Value::Null => true,
                old => old.to_string() != new_value.to_string(),
            }
        };

        let result = ctx.dom_handle.call(doc_key, node, method, args.clone());

        // The host table answers only the methods it implements. Any other
        // name falls through to the interpreter, so the node's JS members win:
        // `hasOwnProperty` comes from `Object.prototype`, and a custom
        // element's class method comes from its prototype.
        if matches!(&result, Some(Err(e)) if e.missing_member) {
            return None;
        }

        if mutating && changed {
            let rec = Value::object();
            rec.as_object().borrow_mut().set(
                "type",
                Value::string(if is_attr { "attributes" } else { "childList" }),
            );

            // `remove`/`replaceWith` mutate the *parent*, so the record's target
            // is the parent, not the removed node itself.
            let record_node = if matches!(method, "remove" | "replaceWith") {
                parent_before.unwrap_or(node)
            } else {
                node
            };
            rec.as_object().borrow_mut().set(
                "target",
                wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, record_node),
            );

            if is_attr {
                rec.as_object().borrow_mut().set(
                    "attributeName",
                    Value::string(attribute_name_of(method, &args)),
                );
                rec.as_object().borrow_mut().set(
                    "attributeNamespace",
                    if matches!(method, "setAttributeNS" | "removeAttributeNS") {
                        match args.first() {
                            Some(v) => v.clone(),
                            None => Value::Null,
                        }
                    } else {
                        Value::Null
                    },
                );
                rec.as_object().borrow_mut().set("oldValue", pre_old_value);
                rec.as_object()
                    .borrow_mut()
                    .set("addedNodes", Value::array(Vec::new()));
                rec.as_object()
                    .borrow_mut()
                    .set("removedNodes", Value::array(Vec::new()));
            } else {
                rec.as_object()
                    .borrow_mut()
                    .set("attributeName", Value::Null);
                rec.as_object()
                    .borrow_mut()
                    .set("attributeNamespace", Value::Null);
                // `oldValue`/`characterDataOldValue` only apply to characterData.
                rec.as_object().borrow_mut().set("oldValue", Value::Null);

                let (mut added, mut removed) = child_changes(method, &args, this);
                if method == "replaceChildren" {
                    removed = kids_before
                        .iter()
                        .map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, *k))
                        .collect();
                }
                rec.as_object()
                    .borrow_mut()
                    .set("addedNodes", Value::array(added.clone()));
                rec.as_object()
                    .borrow_mut()
                    .set("removedNodes", Value::array(removed.clone()));

                // Siblings are relative to the first inserted node, or — if
                // nothing was inserted — the first removed node. Insertions are
                // described from the post-mutation child list, removals from
                // the pre-mutation one.
                let probe = added.first().or_else(|| removed.first()).cloned();
                let probe_id = probe.as_ref().and_then(|v| match v {
                    Value::Object(o) => o.borrow().get("__nodeId").map(|n| n.to_number() as u32),
                    _ => None,
                });
                let (siblings, _post) = if !added.is_empty() {
                    let dom = ctx.dom_handle.doc(doc_key);
                    let d = dom.borrow();
                    (d.node(record_node).children().to_vec(), true)
                } else {
                    (kids_before.clone(), false)
                };
                let (prev, next) =
                    match probe_id.and_then(|id| siblings.iter().position(|k| k.0 == id)) {
                        Some(p) => (
                            if p > 0 { Some(siblings[p - 1]) } else { None },
                            if p + 1 < siblings.len() {
                                Some(siblings[p + 1])
                            } else {
                                None
                            },
                        ),
                        None => (None, None),
                    };
                rec.as_object().borrow_mut().set(
                    "previousSibling",
                    prev.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
                rec.as_object().borrow_mut().set(
                    "nextSibling",
                    next.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
            }

            // Ancestors of the record target, used for `subtree` matching.
            let mut anc: Vec<Value> = Vec::new();
            {
                let dom = ctx.dom_handle.doc(doc_key);
                let d = dom.borrow();
                let mut cur = d.node(record_node).parent();
                while let Some(p) = cur {
                    anc.push(Value::Number(p.0 as f64));
                    cur = d.node(p).parent();
                }
            }
            rec.as_object()
                .borrow_mut()
                .set("ancestors", Value::array(anc));
            swiftforge_js::notify_mutation(rec);
        }
        result
    }
