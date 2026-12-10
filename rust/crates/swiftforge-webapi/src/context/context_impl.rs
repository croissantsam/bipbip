use super::*;
use crate::dom::build_detached;

impl Context for WebContext {
    fn get_global(&self, name: &str) -> Option<Value> {
        // A browser's global object *is* `window`, so a script that assigns
        // `window.Foo = …` (a UMD bundle publishing its global, a page setting
        // a global from an inline handler) can read `Foo` bare afterwards.
        // Lexical scopes are consulted first, so a local binding still shadows
        // this fallback.
        let window = self.active_window();
        if let Value::Object(o) = &window {
            if let Some(v) = o.borrow().get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    fn global_scope_for(&self, window: &Value) -> Option<swiftforge_js::runtime::Env> {
        for f in self.state.frames.borrow().values() {
            if values_match(&f.window, window) {
                return f.globals.clone();
            }
        }
        None
    }

    fn has_prop(&self, object: &Value, key: &str) -> bool {
        // Every HTML node (the document included) has the `on*` event handler
        // IDL attributes even when no handler is set: `"oninput" in document`
        // is true in a browser, and React picks its real input-event path from
        // that test instead of the legacy polyfill.
        let is_handler = key.len() > 2
            && key.starts_with("on")
            && key[2..].chars().all(|c| c.is_ascii_lowercase());
        if !is_handler {
            return false;
        }
        unwrap_node(object).is_some() || values_match(&self.active_window(), object)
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
        // Scroll methods exist on every element. The page's layout has no
        // scroll position to move, so they act as no-ops, but a page calls them
        // outright (`ref.current.scrollTo({top: 0})` on a route change) and a
        // missing one is a crash, not a silent no-op.
        if matches!(
            key,
            "scrollTo" | "scroll" | "scrollBy" | "scrollIntoView" | "scrollIntoViewIfNeeded"
        ) {
            return Some(Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))));
        }

        // An event handler IDL attribute (`el.onclick`) reads back the function
        // the page assigned, even when the wrapper is one built after the
        // assignment: the handler lives in the host's list, not on the wrapper.
        if key.len() > 2 && key.starts_with("on") {
            let event_type = &key[2..];
            let stored = self
                .state
                .handler_props
                .borrow()
                .iter()
                .rev()
                .find(|h| h.doc_key == doc_key && h.node == node && h.event_type == event_type)
                .map(|h| h.callback.clone())
                .unwrap_or(Value::Null);
            return Some(stored);
        }

        // Every node is an EventTarget, the document included: these three are
        // properties (so `typeof document.addEventListener` is `"function"` and
        // a page can pass one around), not only names the interpreter resolves
        // when it sees a call. `dispatchEvent` reaches the same dispatcher as
        // the interpreter's fast path, so both forms behave alike.
        if matches!(
            key,
            "addEventListener" | "removeEventListener" | "dispatchEvent" | "click"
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
                    "click" => {
                        // `element.click()`: the trusted click the user would
                        // make, bubbling and cancelable, dispatched at the node.
                        let opts = Value::object();
                        {
                            let mut o = opts.as_object().borrow_mut();
                            o.set("bubbles", Value::Bool(true));
                            o.set("cancelable", Value::Bool(true));
                        }
                        if std::env::var_os("SF_TRACE_AWAIT").is_some() {
                            eprintln!("click-arm: enter");
                        }
                        let ev = crate::context::make_event("click", &opts, "MouseEvent");
                        let target = wrap_node_keyed(&dom, doc_key, node);
                        // The listener returns at its first `await`: a click is a
                        // task, and the work it starts runs in later ones. Pumping
                        // here would run a long job inside the click.
                        let previous = interp.pump_host_on_await;
                        let previous_deadline = interp.microtask_deadline;
                        interp.pump_host_on_await = false;
                        interp.microtask_deadline =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
                        let result = interp.dispatch_event(target, ev);
                        interp.pump_host_on_await = previous;
                        interp.microtask_deadline = previous_deadline;
                        result.map(|_| Value::Undefined)
                    }
                    _ => {
                        let ev = args.first().cloned().unwrap_or(Value::Undefined);
                        let target = if unwrap_node(&this).is_some() {
                            this.clone()
                        } else {
                            wrap_node_keyed(&dom, doc_key, node)
                        };
                        let previous = interp.pump_host_on_await;
                        let previous_deadline = interp.microtask_deadline;
                        interp.pump_host_on_await = false;
                        interp.microtask_deadline =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
                        let result = interp.dispatch_event(target, ev);
                        interp.pump_host_on_await = previous;
                        interp.microtask_deadline = previous_deadline;
                        result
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
        // `location.href`/`location.hash` are accessors in a browser, so these
        // writes are URL changes, not plain property writes. The location
        // object is ours, so this is where the request has to start.
        if self.is_location(object) {
            // The current URL is the location's own: a frame document resolves
            // against the document it displays, not against the page.
            let current_href = match object {
                Value::Object(o) => o
                    .borrow()
                    .get("href")
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if key == "href" {
                if std::env::var("SF_DEBUG_URL").is_ok() {
                    eprintln!("LOC-HREF-SET cur={current_href} value={}", value.to_string());
                }
                let base = if current_href.is_empty() {
                    self.state.page_url.borrow().clone()
                } else {
                    current_href.clone()
                };
                let resolved = crate::context::absolute_document_url(&resolve_against(
                    &base,
                    &value.to_string(),
                ));
                // A browser shows the new URL straight away; the document itself
                // moves when the embedder loads it.
                if let Value::Object(obj) = object {
                    obj.borrow_mut()
                        .set("href", Value::string(resolved.clone()));
                }
                *self.state.pending_navigation.borrow_mut() =
                    Some(NavigationRequest::get(resolved));
                return true;
            }
            // `location.hash = …` keeps the same document: the fragment moves
            // and a `hashchange` task is queued. Hash routers (director,
            // Backbone.history) learn their first route only from that event.
            if key == "hash" {
                let mut fragment = value.to_string();
                if !fragment.is_empty() && !fragment.starts_with('#') {
                    fragment.insert(0, '#');
                }
                let base = match current_href.find('#') {
                    Some(i) => &current_href[..i],
                    None => current_href.as_str(),
                };
                let new_href = format!("{base}{fragment}");
                if new_href != current_href {
                    if let Value::Object(obj) = object {
                        let mut b = obj.borrow_mut();
                        b.set("hash", Value::string(fragment));
                        b.set("href", Value::string(new_href.clone()));
                    }
                    if let Value::Object(obj) = object {
                        let window = obj.borrow().get("__window").cloned();
                        if let Some(window) = window {
                            schedule_hashchange(
                                &self.state,
                                window,
                                current_href.clone(),
                                new_href,
                            );
                        }
                    }
                }
                return true;
            }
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
            // `iframe.src` reflects the attribute, and layout reads the attribute
            // to find the frame's document. A property on the wrapper alone is
            // lost when the wrapper is built again, and the frame then paints an
            // empty box (Speedometer 3.1 sets its test frame this way).
            self.dom_handle
                .doc(doc_key)
                .borrow_mut()
                .node_mut(node)
                .attributes_mut()
                .set("src".into(), src.clone());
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

        // Event handler IDL attributes (`el.onclick = fn`) are listeners a
        // browser keeps for the element itself. The wrapper the page wrote on
        // can be built again later, so the handler goes in the host's list;
        // `null` removes it, as in a browser.
        if key.len() > 2 && key.starts_with("on") {
            let event_type = key[2..].to_string();
            let mut props = self.state.handler_props.borrow_mut();
            props.retain(|h| {
                !(h.doc_key == doc_key && h.node == node && h.event_type == event_type)
            });
            if matches!(value, Value::Function(_)) {
                props.push(crate::event::HandlerProp {
                    id: crate::event::next_listener_id(),
                    doc_key,
                    node,
                    event_type,
                    callback: value,
                });
            }
            return true;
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
        let mut specs: Vec<swiftforge_js::ListenerSpec> = self
            .state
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
            .collect();
        // A handler attribute is a bubble-phase listener without options, and a
        // browser runs it after the `addEventListener` ones: append it.
        for h in self
            .state
            .handler_props
            .borrow()
            .iter()
            .filter(|h| h.doc_key == doc_key && h.node == nid && h.event_type == event_type)
        {
            specs.push(swiftforge_js::ListenerSpec {
                id: h.id,
                callback: h.callback.clone(),
                capture: false,
                once: false,
                passive: false,
            });
        }
        specs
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
            let dom = self.dom_handle.doc(doc_key);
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
        // A child-list call may have inserted a custom element that no
        // `createElement` upgraded (Lit's renders build their children this
        // way). The host settles them once the current microtask queue drains.
        if is_child {
            self.state.upgrade_pending.set(true);
        }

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
        // A registered tag is upgraded: the constructor and `connectedCallback`
        // run here, once more than a plain element exists.
        if self.state.custom_elements.borrow().contains_key(tag) {
            self.state.upgrade_queue.borrow_mut().push((key, nid));
            self.state.upgrade_pending.set(true);
        }
        Some(wrap_node_keyed(&dom, key, nid))
    }

    fn settle_host(&self, it: &mut swiftforge_js::Interpreter) {
        if !self.state.upgrade_pending.get() {
            return;
        }
        self.state.upgrade_pending.set(false);
        let doc_key = self.state.active_doc.get();
        crate::context::frames::upgrade_custom_elements(it, &self.state, doc_key);
        // A microtask checkpoint only happens between tasks. Settling here can
        // run in the middle of a script — a property write creating a custom
        // element — and draining the queue there would run a scheduled
        // callback inside the effect that queued it (Vue's scheduler then
        // sees its own effect as active and skips the component update). The
        // checkpoint at the end of the script drains the same queue.
        if it.call_depth() == 0 {
            let _ = it.drain_microtasks();
        }
    }

    fn report_error(&self, message: &str) {
        self.state
            .console
            .borrow_mut()
            .push(format!("[uncaught] {message}"));
    }

    fn pump_event_loop(&self) -> Option<swiftforge_js::Value> {
        let cb = next_loop_callback(&self.state)?;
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

/// The next timer already due in this document or one of its frames, without
/// running an animation frame or moving the clock.
fn next_due_timer(state: &Rc<WebState>) -> Option<Value> {
    if let Some(cb) = state.timers.borrow_mut().fire_due() {
        return Some(cb);
    }
    let children: Vec<Rc<WebState>> = state.child_loops.borrow().clone();
    for child in children {
        if let Some(cb) = next_due_timer(&child) {
            return Some(cb);
        }
    }
    None
}

/// The next timer or animation-frame callback this document has due, or one of
/// its frames has.
///
/// Frames run on the embedder's thread and share its pump: a parent's event
/// loop advances a child's timers and `requestAnimationFrame` too, which is how
/// an app inside an `iframe` ever gets to render. Nesting is walked depth first.
fn next_loop_callback(state: &Rc<WebState>) -> Option<Value> {
    {
        let mut timers = state.timers.borrow_mut();
        if let Some(cb) = timers.fire_due() {
            return Some(cb);
        }
        if timers.has_raf() {
            let mut frame = timers.next_frame();
            let first = frame.remove(0);
            for cb in frame {
                timers.schedule_raf(cb);
            }
            return Some(first);
        }
        if timers.advance_to_next_due() {
            // Nothing due and no frame pending: jump to the next timer's due
            // time so real `setTimeout` deadlines (timeouts, retries) can be
            // honoured.
            if let Some(cb) = timers.fire_due() {
                return Some(cb);
            }
        }
    }
    let children: Vec<Rc<WebState>> = state.child_loops.borrow().clone();
    for child in children {
        if let Some(cb) = next_loop_callback(&child) {
            return Some(cb);
        }
    }
    None
}

impl WebContext {
    /// Hand out the next timer that is already due in this document or one of
    /// its frames, without running it, and without moving the clock.
    ///
    /// A host that only draws a page which asks for it (the shell draws a page
    /// whose `has_animations` is true) uses this at a frame boundary: a page
    /// that waits on a timer between frames would otherwise never run again.
    /// Animation frames are not handed out here, because the frame boundary
    /// already runs exactly one batch of them.
    pub fn pump_due_timer(&self) -> Option<Value> {
        next_due_timer(&self.state)
    }

    /// Whether `object` is the window's `location` (and not a plain object that
    /// happens to have an `href`).
    fn is_location(&self, object: &Value) -> bool {
        // Frame documents have their own location object, so identity against
        // the page's is not enough: the marker `mark_location` puts on every
        // location object names them all.
        if let Value::Object(o) = object {
            if matches!(o.borrow().get("__isLocation"), Some(Value::Bool(true))) {
                return true;
            }
        }
        match (object, self.state.location_obj.borrow().as_ref()) {
            (Value::Object(a), Some(Value::Object(b))) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Queue the `hashchange` a `location.hash` write causes.
///
/// The task is queued rather than run inside the assignment, as a browser does:
/// the writing script finishes first, then the window's `hashchange` listeners
/// and `window.onhashchange` see an event carrying `oldURL`/`newURL`.
fn schedule_hashchange(state: &Rc<WebState>, window: Value, old_url: String, new_url: String) {
    let st = state.clone();
    let cb = Value::Function(Rc::new(Function::Native(Box::new(
        move |it, _t, _a| {
            let ev = crate::context::make_event("hashchange", &Value::Undefined, "Event");
            if let Value::Object(o) = &ev {
                let mut b = o.borrow_mut();
                b.set("oldURL", Value::string(old_url.clone()));
                b.set("newURL", Value::string(new_url.clone()));
                b.set("target", window.clone());
                b.set("currentTarget", window.clone());
                b.set("eventPhase", Value::Number(2.0));
                b.set("isTrusted", Value::Bool(true));
            }
            let listeners: Vec<Value> = st
                .window_handlers
                .borrow()
                .iter()
                .filter(|(ty, _)| ty == "hashchange")
                .map(|(_, cb)| cb.clone())
                .collect();
            let mut errors = Vec::new();
            for h in listeners {
                if let Err(e) = it.invoke(window.clone(), h, vec![ev.clone()]) {
                    errors.push(e.to_string());
                }
            }
            let handler = match &window {
                Value::Object(o) => o.borrow().get("onhashchange").cloned(),
                _ => None,
            };
            if let Some(handler) = handler {
                if !matches!(handler, Value::Undefined | Value::Null) {
                    if let Err(e) = it.invoke(window.clone(), handler, vec![ev.clone()]) {
                        errors.push(e.to_string());
                    }
                }
            }
            for e in errors {
                st.console
                    .borrow_mut()
                    .push(format!("[uncaught] hashchange: {e}"));
            }
            Ok(Value::Undefined)
        },
    ))));
    state.timers.borrow_mut().schedule(0.0, None, cb);
}

/// The next node after `cur` in document order, or `None` at the end of the
/// tree `cur` belongs to (a detached fragment ends at its own root).
fn tree_next(d: &swiftforge_dom::Document, cur: swiftforge_dom::NodeId) -> Option<swiftforge_dom::NodeId> {
    if let Some(c) = d.node(cur).children().first() {
        return Some(*c);
    }
    let mut n = cur;
    loop {
        let parent = d.node(n).parent()?;
        let kids = d.node(parent).children();
        if let Some(pos) = kids.iter().position(|k| *k == n) {
            if let Some(sibling) = kids.get(pos + 1) {
                return Some(*sibling);
            }
        }
        n = parent;
    }
}

/// The node before `cur` in document order: its last preceding sibling's
/// deepest last child, or its parent.
fn tree_prev(d: &swiftforge_dom::Document, cur: swiftforge_dom::NodeId) -> Option<swiftforge_dom::NodeId> {
    let parent = d.node(cur).parent()?;
    let kids = d.node(parent).children();
    let pos = kids.iter().position(|k| *k == cur)?;
    if pos == 0 {
        return Some(parent);
    }
    let mut n = kids[pos - 1];
    while let Some(c) = d.node(n).children().last() {
        n = *c;
    }
    Some(n)
}
