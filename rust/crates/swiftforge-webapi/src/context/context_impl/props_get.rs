use super::super::*;

pub(super) fn get_prop(ctx: &WebContext, object: &Value, key: &str) -> Option<Value> {
        // Identity markers on wrapped DOM nodes (used by the interpreter to
        // distinguish host nodes from plain JS objects).
        if matches!(key, "__nodeId" | "__docKey" | "__tag") {
            if let Value::Object(o) = object {
                return o.borrow().get(key).cloned();
            }
        }
        let node = unwrap_node(object)?;
        let doc_key = unwrap_doc_key(object);
        if !crate::dom::node_in_range(&ctx.dom_handle, doc_key, node) {
            return None;
        }
        if let Some(noop) = crate::dom::scroll_noop(key) {
            return Some(noop);
        }

        // An event handler IDL attribute (`el.onclick`) reads back the function
        // the page assigned, even when the wrapper is one built after the
        // assignment: the handler lives in the host's list, not on the wrapper.
        if key.len() > 2 && key.starts_with("on") {
            let event_type = &key[2..];
            let stored = ctx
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
            let state = ctx.state.clone();
            let dom = ctx.dom_handle.doc(doc_key);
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
            return ctx
                .state
                .shadow_roots
                .borrow()
                .get(&(doc_key, node))
                .cloned();
        }

        // iframe nested-document model.
        let tag = ctx
            .dom_handle
            .doc(doc_key)
            .borrow()
            .node(node)
            .tag()
            .unwrap_or("")
            .to_string();
        // `form.submit()`: the request its submit button would make.
        if key == "submit" && tag == "form" {
            let state = ctx.state.clone();
            let dom = ctx.dom_handle.doc(doc_key);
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
        if ctx.dom_handle.doc(doc_key).borrow().node(node).kind()
            == swiftforge_dom::NodeKind::Document
        {
            if key == "getSelection" {
                let handle = ctx.dom_handle.clone();
                let state = ctx.state.clone();
                return Some(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| {
                        Ok(crate::selection::current_selection(&handle, &state, doc_key))
                    },
                )))));
            }
            if key == "createRange" {
                let handle = ctx.dom_handle.clone();
                return Some(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(crate::selection::create_range(&handle, doc_key)),
                )))));
            }
        }
        if tag == "template" && key == "content" {
            let dom = ctx.dom_handle.doc(doc_key);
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
                    return ctx.content_document(doc_key, node);
                }
                "contentWindow" => {
                    return ctx.content_window(doc_key, node);
                }
                _ => {}
            }
        }

        // ownerDocument -> the wrapped document for this node's document.
        if key == "ownerDocument" {
            let dom = ctx.dom_handle.doc(doc_key);
            let root = dom.borrow().root();
            let dv = wrap_node_keyed(&dom, doc_key, root);
            return Some(dv);
        }
        // document.defaultView / ownerDocument.defaultView
        if key == "defaultView" {
            return Some(ctx.default_view_for(doc_key));
        }
        // body / documentElement on document nodes
        let is_doc = ctx.dom_handle.doc(doc_key).borrow().node(node).kind()
            == swiftforge_dom::NodeKind::Document;
        if is_doc {
            match key {
                "body" => {
                    let dom = ctx.dom_handle.doc(doc_key);
                    let b = find_tag(&dom.borrow(), "body");
                    return Some(
                        b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                            .unwrap_or(Value::Null),
                    );
                }
                "head" => {
                    let dom = ctx.dom_handle.doc(doc_key);
                    let b = find_tag(&dom.borrow(), "head");
                    return Some(
                        b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                            .unwrap_or(Value::Null),
                    );
                }
                "documentElement" => {
                    let dom = ctx.dom_handle.doc(doc_key);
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
                    let dom = ctx.dom_handle.doc(doc_key);
                    return Some(match ctx.state.current_script.get() {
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

        if let Some(inst) = ctx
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

        ctx.dom_handle.get(doc_key, node, key)
    }
