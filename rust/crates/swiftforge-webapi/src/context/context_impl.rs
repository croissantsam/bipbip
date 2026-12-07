use super::*;
use crate::dom::build_detached;

impl Context for WebContext {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }

    fn get_prop(&self, object: &Value, key: &str) -> Option<Value> {
        // Identity markers on wrapped DOM nodes (used by the interpreter to
        // distinguish host nodes from plain JS objects).
        if matches!(key, "__nodeId" | "__docKey" | "__tag") {
            if let Value::Object(o) = object {
                return o.borrow().get(key).cloned();
            }
        }
        let node = unwrap_node(object)?;
        let doc_key = unwrap_doc_key(object);

        // Every node is an EventTarget, the document included: these three are
        // properties (so `typeof document.addEventListener` is `"function"` and
        // a page can pass one around), not only names the interpreter resolves
        // when it sees a call. `dispatchEvent` reaches the same dispatcher as
        // the interpreter's fast path, so both forms behave alike.
        if matches!(
            key,
            "addEventListener" | "removeEventListener" | "dispatchEvent"
        ) {
            let state = self.state.clone();
            let dom = self.dom_handle.doc(doc_key);
            let method = key.to_string();
            return Some(Value::Function(Rc::new(Function::Native(Box::new(
                move |interp, this, args| match method.as_str() {
                    "addEventListener" => {
                        let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
                        let opts = listener_options(args.get(2));
                        state.handlers.borrow_mut().push(crate::event::Listener {
                            id: crate::event::next_listener_id(),
                            doc_key,
                            node,
                            event_type,
                            callback,
                            capture: opts.capture,
                            once: opts.once,
                            passive: opts.passive,
                        });
                        Ok(Value::Undefined)
                    }
                    "removeEventListener" => {
                        let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let callback = args.get(1).cloned();
                        let capture = listener_options(args.get(2)).capture;
                        state.handlers.borrow_mut().retain(|h| {
                            let same = h.doc_key == doc_key
                                && h.node == node
                                && h.event_type == event_type
                                && h.capture == capture;
                            match &callback {
                                Some(c) => !(same && values_match(c, &h.callback)),
                                None => !same,
                            }
                        });
                        Ok(Value::Undefined)
                    }
                    _ => {
                        let ev = args.first().cloned().unwrap_or(Value::Undefined);
                        let target = if unwrap_node(&this).is_some() {
                            this.clone()
                        } else {
                            wrap_node_keyed(&dom, doc_key, node)
                        };
                        interp.dispatch_event(target, ev)
                    }
                },
            )))));
        }

        if key == "shadowRoot" {
            return self
                .state
                .shadow_roots
                .borrow()
                .get(&(doc_key, node))
                .cloned();
        }

        // iframe nested-document model.
        let tag = self
            .dom_handle
            .doc(doc_key)
            .borrow()
            .node(node)
            .tag()
            .unwrap_or("")
            .to_string();
        // `form.submit()`: the request its submit button would make.
        if key == "submit" && tag == "form" {
            let state = self.state.clone();
            let dom = self.dom_handle.doc(doc_key);
            return Some(Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| {
                    crate::forms::submit(&dom, &state, node);
                    Ok(Value::Undefined)
                },
            )))));
        }
        // `document.createRange()` and `document.getSelection()`: ranges read
        // the DOM the page already has, and the Selection is the one object the
        // state keeps, so `document` and `window` return the same value.
        if self.dom_handle.doc(doc_key).borrow().node(node).kind()
            == swiftforge_dom::NodeKind::Document
        {
            if key == "getSelection" {
                let handle = self.dom_handle.clone();
                let state = self.state.clone();
                return Some(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| {
                        Ok(crate::selection::current_selection(&handle, &state, doc_key))
                    },
                )))));
            }
            if key == "createRange" {
                let handle = self.dom_handle.clone();
                return Some(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(crate::selection::create_range(&handle, doc_key)),
                )))));
            }
        }
        if tag == "template" && key == "content" {
            let dom = self.dom_handle.doc(doc_key);
            let kids: Vec<swiftforge_dom::NodeId> = {
                let d = dom.borrow();
                d.node(node).children().to_vec()
            };
            let snapshots: Vec<NodeSnapshot> = {
                let d = dom.borrow();
                kids.iter().map(|&k| snapshot_node(&d, k)).collect()
            };
            let frag_id = dom.borrow_mut().create_element("#fragment");
            {
                let mut d = dom.borrow_mut();
                for s in snapshots {
                    build_snapshot(&mut d, s, frag_id);
                }
            }
            return Some(wrap_node_keyed(&dom, doc_key, frag_id));
        }
        let is_frame = tag == "iframe";
        if is_frame {
            match key {
                "contentDocument" => {
                    return self.content_document(doc_key, node);
                }
                "contentWindow" => {
                    return self.content_window(doc_key, node);
                }
                _ => {}
            }
        }

        // ownerDocument -> the wrapped document for this node's document.
        if key == "ownerDocument" {
            let dom = self.dom_handle.doc(doc_key);
            let root = dom.borrow().root();
            let dv = wrap_node_keyed(&dom, doc_key, root);
            return Some(dv);
        }
        // document.defaultView / ownerDocument.defaultView
        if key == "defaultView" {
            return Some(self.default_view_for(doc_key));
        }
        // body / documentElement on document nodes
        let is_doc = self.dom_handle.doc(doc_key).borrow().node(node).kind()
            == swiftforge_dom::NodeKind::Document;
        if is_doc {
            match key {
                "body" => {
                    let dom = self.dom_handle.doc(doc_key);
                    let b = find_tag(&dom.borrow(), "body");
                    return Some(
                        b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                            .unwrap_or(Value::Null),
                    );
                }
                "head" => {
                    let dom = self.dom_handle.doc(doc_key);
                    let b = find_tag(&dom.borrow(), "head");
                    return Some(
                        b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                            .unwrap_or(Value::Null),
                    );
                }
                "documentElement" => {
                    let dom = self.dom_handle.doc(doc_key);
                    let b = dom
                        .borrow()
                        .descendants(dom.borrow().root())
                        .into_iter()
                        .find(|&id| {
                            dom.borrow().node(id).kind() == swiftforge_dom::NodeKind::Element
                        });
                    return Some(
                        b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                            .unwrap_or(Value::Null),
                    );
                }
                "currentScript" => {
                    let dom = self.dom_handle.doc(doc_key);
                    return Some(match self.state.current_script.get() {
                        Some(id) if doc_key == 0 => wrap_node_keyed(&dom, doc_key, id),
                        _ => Value::Null,
                    });
                }
                "readyState" => {
                    return Some(Value::string("complete"));
                }
                _ => {}
            }
        }
        // elementFromPoint
        if key == "elementFromPoint" { /* handled as method */ }

        if let Some(inst) = self
            .state
            .custom_instances
            .borrow()
            .get(&(doc_key, node))
            .cloned()
        {
            if let Value::Object(o) = &inst {
                let b = o.borrow();
                if let Some(v) = b.get(key) {
                    return Some(v.clone());
                }
                let mut proto = b.proto.clone();
                while let Some(Value::Object(p)) = proto {
                    let pb = p.borrow();
                    if let Some(v) = pb.get(key) {
                        return Some(v.clone());
                    }
                    proto = pb.proto.clone();
                }
            }
        }

        self.dom_handle.get(doc_key, node, key)
    }

    fn set_prop(&self, object: &Value, key: &str, value: Value) -> bool {
        // `location.href = …` is an assignment to an accessor in a browser, and
        // it navigates. The location object is ours, so this write is where the
        // request has to start.
        if key == "href" && self.is_location(object) {
            let base = self.state.page_url.borrow().clone();
            let resolved = resolve_against(&base, &value.to_string());
            // A browser shows the new URL straight away; the document itself
            // moves when the embedder loads it.
            if let Value::Object(obj) = object {
                obj.borrow_mut()
                    .set("href", Value::string(resolved.clone()));
            }
            *self.state.pending_navigation.borrow_mut() = Some(NavigationRequest::get(resolved));
            return true;
        }
        let node = match unwrap_node(object) {
            Some(n) => n,
            None => return false,
        };
        let doc_key = unwrap_doc_key(object);
        let tag = self
            .dom_handle
            .doc(doc_key)
            .borrow()
            .node(node)
            .tag()
            .unwrap_or("")
            .to_string();
        let is_frame = tag == "iframe";

        if is_frame && key == "src" {
            let src = value.to_string();
            object
                .as_object()
                .borrow_mut()
                .set("src", Value::string(src.clone()));
            // schedule frame load as a 0 timer; nested scripts run in frame ctx;
            // onload fires after nested scripts complete.
            let state = self.state.clone();
            let obj = object.clone();
            let f = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                load_frame(it, &state, &obj, doc_key, node, &src)?;
                Ok(Value::Undefined)
            }))));
            self.state.timers.borrow_mut().schedule(0.0, None, f);
            return true;
        }

        // onload/onerror etc: store on object; don't route to DOM attributes.
        if key.starts_with("on") {
            return false;
        }

        let content_key = matches!(
            key,
            "textContent" | "nodeValue" | "data" | "innerHTML" | "innerText"
        );
        let pre = if content_key {
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            Some((
                d.node(node).kind(),
                d.text_content(node),
                d.node(node).children().to_vec(),
                d.node(node).parent(),
            ))
        } else {
            None
        };

        let result = self.dom_handle.set(doc_key, node, key, value.clone());

        // Content writes are "replace all": they surface as a `childList`
        // record on elements and a `characterData` record on text nodes.
        if let Some((kind, old_text, old_kids, parent)) = pre {
            let (new_text, new_kids) = {
                let dom = self.dom_handle.doc(doc_key);
                let d = dom.borrow();
                (d.text_content(node), d.node(node).children().to_vec())
            };
            if old_text != new_text || old_kids != new_kids {
                let is_text_like = matches!(
                    kind,
                    swiftforge_dom::NodeKind::Text | swiftforge_dom::NodeKind::Comment
                );
                let rec = Value::object();
                rec.as_object()
                    .borrow_mut()
                    .set("attributeName", Value::Null);
                rec.as_object()
                    .borrow_mut()
                    .set("attributeNamespace", Value::Null);

                if is_text_like {
                    let siblings = parent
                        .map(|p| {
                            let dom = self.dom_handle.doc(doc_key);
                            let d = dom.borrow();
                            d.node(p).children().to_vec()
                        })
                        .unwrap_or_default();
                    let pos = siblings.iter().position(|k| *k == node);
                    let (prev, next) = match pos {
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
                    rec.as_object()
                        .borrow_mut()
                        .set("type", Value::string("characterData"));
                    rec.as_object()
                        .borrow_mut()
                        .set("oldValue", Value::string(old_text));
                    rec.as_object()
                        .borrow_mut()
                        .set("addedNodes", Value::array(Vec::new()));
                    rec.as_object()
                        .borrow_mut()
                        .set("removedNodes", Value::array(Vec::new()));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                } else {
                    let wrap_all = |ids: &[swiftforge_dom::NodeId]| -> Vec<Value> {
                        ids.iter()
                            .map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, *k))
                            .collect()
                    };
                    // Siblings of the first inserted node (post-mutation), or —
                    // when nothing was inserted — of the first removed one.
                    let (probe_list, probe_ids, _post) = if !new_kids.is_empty() {
                        (&new_kids, &new_kids, true)
                    } else {
                        (&old_kids, &old_kids, false)
                    };
                    let pos = probe_ids
                        .first()
                        .and_then(|id| probe_list.iter().position(|k| k == id));
                    let (prev, next) = match pos {
                        Some(p) => (
                            if p > 0 { Some(probe_list[p - 1]) } else { None },
                            if p + 1 < probe_list.len() {
                                Some(probe_list[p + 1])
                            } else {
                                None
                            },
                        ),
                        None => (None, None),
                    };
                    rec.as_object()
                        .borrow_mut()
                        .set("type", Value::string("childList"));
                    rec.as_object().borrow_mut().set("oldValue", Value::Null);
                    rec.as_object()
                        .borrow_mut()
                        .set("removedNodes", Value::array(wrap_all(&old_kids)));
                    rec.as_object()
                        .borrow_mut()
                        .set("addedNodes", Value::array(wrap_all(&new_kids)));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                }

                rec.as_object().borrow_mut().set("target", object.clone());

                // Ancestors of the record target, for `subtree` matching.
                let mut anc: Vec<Value> = Vec::new();
                {
                    let dom = self.dom_handle.doc(doc_key);
                    let d = dom.borrow();
                    let mut cur = d.node(node).parent();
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
        }
        result
    }

    fn event_path(&self, node: &Value) -> Vec<Value> {
        let Some(nid) = unwrap_node(node) else {
            return vec![node.clone()];
        };
        let doc_key = unwrap_doc_key(node);
        let dom = self.dom_handle.doc(doc_key);
        let mut path = vec![node.clone()];
        {
            let d = dom.borrow();
            let mut cur = d.node(nid).parent();
            while let Some(p) = cur {
                path.push(wrap_node_keyed(&dom, doc_key, p));
                cur = d.node(p).parent();
            }
        }
        path
    }

    fn node_listeners(&self, node: &Value, event_type: &str) -> Vec<swiftforge_js::ListenerSpec> {
        let Some(nid) = unwrap_node(node) else {
            return Vec::new();
        };
        let doc_key = unwrap_doc_key(node);
        self.state
            .handlers
            .borrow()
            .iter()
            .filter(|h| {
                h.doc_key == doc_key && h.node == nid && h.event_type == event_type
            })
            .map(|h| swiftforge_js::ListenerSpec {
                id: h.id,
                callback: h.callback.clone(),
                capture: h.capture,
                once: h.once,
                passive: h.passive,
            })
            .collect()
    }

    fn remove_listener(&self, id: u64) {
        self.state.handlers.borrow_mut().retain(|h| h.id != id);
    }

    fn make_event(&self, type_: &str, bubbles: bool, cancelable: bool) -> Option<Value> {
        let ev = crate::context::make_event(type_, &Value::Undefined, "Event");
        if let Value::Object(o) = &ev {
            let mut b = o.borrow_mut();
            b.set("bubbles", Value::Bool(bubbles));
            b.set("cancelable", Value::Bool(cancelable));
            // The host raises this one, so the page may trust it.
            b.set("isTrusted", Value::Bool(true));
        }
        Some(ev)
    }

    fn call_method(
        &self,
        this: &Value,
        method: &str,
        args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        let node = unwrap_node(this)?;
        let doc_key = unwrap_doc_key(this);

        // `document.createRange()` and `document.getSelection()`: the range is
        // built here (it reads the same DOM), and the selection is the one the
        // state keeps so `window.getSelection()` returns the same object.
        if method == "createRange" || method == "getSelection" {
            let is_doc = self.dom_handle.doc(doc_key).borrow().node(node).kind()
                == swiftforge_dom::NodeKind::Document;
            if is_doc {
                if method == "createRange" {
                    let handle = self.dom_handle.clone();
                    return Some(Ok(crate::selection::create_range(&handle, doc_key)));
                }
                return Some(Ok(crate::selection::current_selection(
                    &self.dom_handle,
                    &self.state,
                    doc_key,
                )));
            }
        }

        // `form.submit()`: encode the form and ask the embedder to load it.
        if method == "submit" {
            let dom = self.dom_handle.doc(doc_key);
            let is_form = dom.borrow().node(node).tag() == Some("form");
            if is_form {
                crate::forms::submit(&dom, &self.state, node);
                return Some(Ok(Value::Undefined));
            }
        }

        if method == "addEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
            let opts = listener_options(args.get(2));
            self.add_handler(doc_key, node, event_type, cb, opts);
            return Some(Ok(Value::Undefined));
        }
        if method == "removeEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned();
            // Only `capture` identifies a registration: `once`/`passive` are
            // not part of it, so a listener is removed by phase and callback.
            let capture = listener_options(args.get(2)).capture;
            let mut handlers = self.state.handlers.borrow_mut();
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
            let ev = make_event("", &Value::Undefined, "Event");
            return Some(Ok(ev));
        }
        // document.elementFromPoint
        if method == "elementFromPoint" {
            return Some(Ok(Value::Null));
        }
        if method == "createTreeWalker" {
            let root_val = args.first().cloned().unwrap_or(Value::Null);
            let filter = args.get(2).cloned().unwrap_or(Value::Undefined);
            let dom = self.dom_handle.doc(doc_key);
            let mut nodes: Vec<Value> = Vec::new();
            if let Some(rid) = crate::dom::unwrap_node(&root_val) {
                let ids = {
                    let d = dom.borrow();
                    d.descendants(rid)
                };
                nodes.extend(ids.into_iter().map(|id| wrap_node_keyed(&dom, doc_key, id)));
            }
            let walker = Value::object();
            if let Value::Object(o) = &walker {
                o.borrow_mut().set("currentNode", root_val.clone());
                o.borrow_mut().set("root", root_val.clone());
                o.borrow_mut().set(
                    "whatToShow",
                    Value::Number(args.get(1).map(|v| v.to_number()).unwrap_or(1.0)),
                );
                // `whatToShow` is a bitmask (1 = elements, 4 = text, ...); it
                // filters `nextNode`/`previousNode` even without a filter.
                let whats = args.get(1).map(|v| v.to_number()).unwrap_or(1.0) as u32;
                let dom_next = dom.clone();
                let dom_prev = dom.clone();
                let nodes_next = nodes.clone();
                let nodes_prev = nodes.clone();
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
                        let pos = nodes_next
                            .iter()
                            .position(|n| n.strict_eq(&cur))
                            .map(|p| p + 1)
                            .unwrap_or(0);
                        for n in nodes_next.iter().skip(pos) {
                            let visible = match crate::dom::unwrap_node(n) {
                                Some(nid) => {
                                    let d = dom_next.borrow();
                                    if d.node(nid).tag().is_some() {
                                        whats & 1 != 0
                                    } else {
                                        whats & 4 != 0
                                    }
                                }
                                None => true,
                            };
                            let accept = visible
                                && if matches!(filter, Value::Undefined | Value::Null) {
                                    true
                                } else {
                                    match it.invoke(
                                        Value::Undefined,
                                        filter.clone(),
                                        vec![n.clone()],
                                    ) {
                                        Ok(v) => v.is_truthy(),
                                        Err(_) => true,
                                    }
                                };
                            if accept {
                                if let Value::Object(o) = &this {
                                    o.borrow_mut().set("currentNode", n.clone());
                                }
                                return Ok(n.clone());
                            }
                        }
                        if let Value::Object(o) = &this {
                            o.borrow_mut().set("currentNode", Value::Null);
                        }
                        Ok(Value::Null)
                    })))),
                );
                let nodes_prev = nodes.clone();
                o.borrow_mut().set(
                    "previousNode",
                    Value::Function(Rc::new(Function::Native(Box::new(move |_it, this, _a| {
                        if let Value::Object(o) = &this {
                            let cur = o
                                .borrow()
                                .get("currentNode")
                                .cloned()
                                .unwrap_or(Value::Null);
                            let pos = nodes_prev
                                .iter()
                                .position(|n| n.strict_eq(&cur))
                                .unwrap_or(0);
                            for n in nodes_prev.iter().take(pos).rev() {
                                let visible = match crate::dom::unwrap_node(n) {
                                    Some(nid) => {
                                        let d = dom_prev.borrow();
                                        if d.node(nid).tag().is_some() {
                                            whats & 1 != 0
                                        } else {
                                            whats & 4 != 0
                                        }
                                    }
                                    None => true,
                                };
                                if !visible {
                                    continue;
                                }
                                o.borrow_mut().set("currentNode", n.clone());
                                return Ok(n.clone());
                            }
                        }
                        Ok(Value::Null)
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
                    let src = self.dom_handle.doc(src_key);
                    let d = src.borrow();
                    snapshot_node(&d, sid)
                };
                let dom = self.dom_handle.doc(doc_key);
                let copy = {
                    let mut dst = dom.borrow_mut();
                    build_detached(&mut dst, snap)
                };
                return Some(Ok(wrap_node_keyed(&dom, doc_key, copy)));
            }
            return Some(Ok(Value::Null));
        }
        if method == "attachShadow" {
            let dom = self.dom_handle.doc(doc_key);
            let nid = dom.borrow_mut().create_element("#shadow-root");
            dom.borrow_mut().append(node, nid);
            let shadow = wrap_node_keyed(&dom, doc_key, nid);
            self.state
                .shadow_roots
                .borrow_mut()
                .insert((doc_key, node), shadow.clone());
            return Some(Ok(shadow));
        }
        // click / focus: dispatch a 'click'/'focus' event then noop. click on checkbox toggles.
        if method == "click" {
            // toggle checkbox `checked`
            let dom = self.dom_handle.doc(doc_key);
            let tag = dom.borrow().node(node).tag().unwrap_or("").to_string();
            let ty = dom
                .borrow()
                .node(node)
                .attributes()
                .get("type")
                .unwrap_or("")
                .to_string();
            if tag == "input" && ty == "checkbox" {
                let cur = dom
                    .borrow()
                    .node(node)
                    .attributes()
                    .get("checked")
                    .is_some();
                let now =
                    !cur || dom.borrow().node(node).attributes().get("checked") == Some("true");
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
                let _ = now;
                let _ = cur;
            }
            return Some(Ok(Value::Undefined));
        }
        if method == "focus" || method == "blur" {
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

        // ---- snapshot the state the record must describe *before* mutating ----
        let (parent_before, kids_before) = {
            let dom = self.dom_handle.doc(doc_key);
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
            let dom = self.dom_handle.doc(doc_key);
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

        let result = self.dom_handle.call(doc_key, node, method, args.clone());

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
                wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, record_node),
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
                        .map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, *k))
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
                    let dom = self.dom_handle.doc(doc_key);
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
                    prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
                rec.as_object().borrow_mut().set(
                    "nextSibling",
                    next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
            }

            // Ancestors of the record target, used for `subtree` matching.
            let mut anc: Vec<Value> = Vec::new();
            {
                let dom = self.dom_handle.doc(doc_key);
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

    fn get_original_name(&self, module_url: &str, offset: usize) -> Option<String> {
        let sm = self.state.sourcemaps.borrow().get(module_url).cloned()?;
        let src = self.get_module_source(module_url)?;
        // byte offset -> (0-based line, 0-based column)
        let mut line = 0usize;
        let mut col = 0usize;
        for (i, c) in src.char_indices() {
            if i >= offset {
                break;
            }
            if c == '\n' {
                line += 1;
                col = 0;
            } else {
                col += c.len_utf8();
            }
        }
        sm.original_name(line, col).map(|s| s.to_string())
    }

    fn get_module_source(&self, spec: &str) -> Option<String> {
        if let Some(src) = self.state.modules.borrow().get(spec) {
            return Some(src.clone());
        }
        // On-demand fetch (dynamic import of an absolute http(s) URL).
        if let Some(f) = self.state.fetcher.borrow().clone() {
            if spec.starts_with("http") {
                if let Ok(r) = f.fetch(spec, swiftforge_net::RedirectPolicy::default()) {
                    let src = r.into_resource().text();
                    self.state
                        .modules
                        .borrow_mut()
                        .insert(spec.to_string(), src.clone());
                    return Some(src);
                }
            }
        }
        // Resolve relative imports of nested-frame scripts from the mirror.
        let root = self.state.mirror_root.borrow().clone();
        if root.is_empty() || root == "." {
            return None;
        }
        let path = spec
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_string();
        let fetcher = swiftforge_net::FileFetcher::new(&root);
        let src = swiftforge_net::Fetcher::fetch(
            &fetcher,
            &path,
            swiftforge_net::RedirectPolicy::default(),
        )
        .ok()?
        .into_resource()
        .text();
        self.state
            .modules
            .borrow_mut()
            .insert(spec.to_string(), src.clone());
        Some(src)
    }

    fn create_element(&self, tag: &str) -> Option<Value> {
        let key = self.state.active_doc.get();
        let dom = self.dom_handle.doc(key);
        let nid = dom.borrow_mut().create_element(tag);
        Some(wrap_node_keyed(&dom, key, nid))
    }

    fn node_event_handlers(&self, node: &Value, event_type: &str) -> Vec<swiftforge_js::Value> {
        let nid = match unwrap_node(node) {
            Some(n) => n,
            None => return Vec::new(),
        };
        let doc_key = unwrap_doc_key(node);
        let mut ids = vec![nid];
        {
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            let mut cur = d.node(nid).parent();
            while let Some(p) = cur {
                ids.push(p);
                cur = d.node(p).parent();
            }
        }
        let handlers = self.state.handlers.borrow();
        let mut out = Vec::new();
        for id in ids {
            for h in handlers.iter() {
                if h.doc_key == doc_key && h.node == id && h.event_type == event_type {
                    out.push(h.callback.clone());
                }
            }
        }
        out
    }

    fn pump_event_loop(&self) -> Option<swiftforge_js::Value> {
        let cb = {
            let mut timers = self.state.timers.borrow_mut();
            if let Some(cb) = timers.fire_due() {
                Some(cb)
            } else if timers.has_raf() {
                let mut frame = timers.next_frame();
                let first = frame.remove(0);
                for cb in frame {
                    timers.schedule_raf(cb);
                }
                Some(first)
            } else if timers.advance_to_next_due() {
                // Nothing due and no frame pending: jump to the next timer's due
                // time so real `setTimeout` deadlines (timeouts, retries) can be
                // honoured.
                timers.fire_due()
            } else {
                None
            }
        }?;
        // Only a real callback spends the allowance: an `await` with nothing to
        // pump must not drain the document's timer fires.
        let remaining = self.state.pump_budget.get();
        if remaining == 0 {
            return None;
        }
        self.state.pump_budget.set(remaining - 1);
        self.state.pump_fires.set(self.state.pump_fires.get() + 1);
        Some(cb)
    }
}

impl WebContext {
    /// Whether `object` is the window's `location` (and not a plain object that
    /// happens to have an `href`).
    fn is_location(&self, object: &Value) -> bool {
        match (object, self.state.location_obj.borrow().as_ref()) {
            (Value::Object(a), Some(Value::Object(b))) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
