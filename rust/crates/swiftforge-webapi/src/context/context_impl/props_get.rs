use super::super::*;

use crate::dom::SharedDom;

/// A property read on a DOM node wrapper.
///
/// The order of the checks is the order a browser resolves them in: identity
/// markers, then the node's own host tables, then the document, then the
/// element. Each family lives in the helper that names it.
pub(super) fn get_prop(ctx: &WebContext, object: &Value, key: &str) -> Option<Value> {
    if let Some(value) = identity_marker(object, key) {
        return Some(value);
    }
    let node = unwrap_node(object)?;
    let doc_key = unwrap_doc_key(object);
    if !crate::dom::node_in_range(&ctx.dom_handle, doc_key, node) {
        return None;
    }
    if let Some(noop) = crate::dom::scroll_noop(key) {
        return Some(noop);
    }
    // An event handler IDL attribute (`el.onclick`) reads back the function the
    // page assigned: the handler lives in the host's list, not on the wrapper.
    if key.len() > 2 && key.starts_with("on") {
        return Some(handler_prop_value(ctx, doc_key, node, &key[2..]));
    }
    // Every node is an EventTarget, the document included: these are
    // properties (so `typeof document.addEventListener` is `"function"`), not
    // only names the interpreter resolves when it sees a call.
    if is_event_target_key(key) {
        return Some(event_target_method(ctx, doc_key, node, key));
    }
    // Fullscreen: `el.requestFullscreen()` on an element, and the three
    // document members below (`swiftforge-device`).
    if key == "requestFullscreen" {
        return Some(swiftforge_device::fullscreen::request(&ctx.state, doc_key, node));
    }
    // The popover methods fire `beforetoggle` and `toggle`, and a canceled
    // `beforetoggle` must stop the change: both need the interpreter, which
    // only a property function receives. Answering them here (as
    // `requestFullscreen` does) keeps the host method table from swallowing the
    // call before the events can run.
    if matches!(key, "showPopover" | "hidePopover" | "togglePopover") {
        let dom = ctx.dom_handle.doc(doc_key);
        let method = key.to_string();
        return Some(Value::Function(std::rc::Rc::new(
            swiftforge_js::Function::Native(Box::new(move |interp, _this, _args| {
                crate::dom::popover::call(interp, &dom, doc_key, node, &method)
            })),
        )));
    }
    if key == "shadowRoot" {
        return ctx
            .state
            .shadow_roots
            .borrow()
            .get(&(doc_key, node))
            .cloned();
    }
    let tag = node_tag(ctx, doc_key, node);
    if key == "submit" && tag == "form" {
        return Some(submit_method(ctx, doc_key, node));
    }
    let is_doc = is_document(ctx, doc_key, node);
    // `animate()` and `getAnimations()` are the page's entry to the animations
    // family, which owns the model and the sampling (ADR 0081).
    if let Some(value) = super::animations::method(doc_key, (!is_doc).then_some(node), key) {
        return Some(value);
    }
    if is_doc {
        if let Some(method) = document_range_method(ctx, doc_key, key) {
            return Some(method);
        }
    }
    if tag == "template" && key == "content" {
        return Some(template_content(ctx, doc_key, node));
    }
    // iframe nested-document model.
    if tag == "iframe" {
        match key {
            "contentDocument" => return ctx.content_document(doc_key, node),
            "contentWindow" => return ctx.content_window(doc_key, node),
            _ => {}
        }
    }
    if key == "ownerDocument" {
        return Some(owner_document(ctx, doc_key));
    }
    // document.defaultView / ownerDocument.defaultView
    if key == "defaultView" {
        return Some(ctx.default_view_for(doc_key));
    }
    if is_doc {
        if let Some(value) = document_node_prop(ctx, doc_key, key) {
            return Some(value);
        }
    }
    if let Some(value) = custom_instance_prop(ctx, doc_key, node, key) {
        return Some(value);
    }
    ctx.dom_handle.get(doc_key, node, key)
}

/// Identity markers on wrapped DOM nodes, which the interpreter reads to tell
/// a host node from a plain JS object.
fn identity_marker(object: &Value, key: &str) -> Option<Value> {
    if !matches!(key, "__nodeId" | "__docKey" | "__tag") {
        return None;
    }
    match object {
        Value::Object(o) => o.borrow().get(key).cloned(),
        _ => None,
    }
}

/// `el.onclick`: the callback the page last assigned, or `null`.
fn handler_prop_value(ctx: &WebContext, doc_key: usize, node: NodeId, event_type: &str) -> Value {
    ctx.state
        .handler_props
        .borrow()
        .iter()
        .rev()
        .find(|h| h.doc_key == doc_key && h.node == node && h.event_type == event_type)
        .map(|h| h.callback.clone())
        .unwrap_or(Value::Null)
}

fn is_event_target_key(key: &str) -> bool {
    matches!(
        key,
        "addEventListener" | "removeEventListener" | "dispatchEvent" | "click"
    )
}

/// The four `EventTarget` members, as one native closure that answers the name
/// it was built for. `dispatchEvent` reaches the same dispatcher as the
/// interpreter's fast path, so both forms behave alike.
fn event_target_method(ctx: &WebContext, doc_key: usize, node: NodeId, key: &str) -> Value {
    let state = ctx.state.clone();
    let dom = ctx.dom_handle.doc(doc_key);
    let method = key.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |interp, this, args| match method.as_str() {
            "addEventListener" => add_listener(&state, doc_key, node, &args),
            "removeEventListener" => remove_listener(&state, doc_key, node, &args),
            "click" => dispatch_click(interp, &dom, doc_key, node),
            _ => dispatch_event(interp, &dom, doc_key, node, &this, &args),
        },
    ))))
}

fn add_listener(
    state: &Rc<WebState>,
    doc_key: usize,
    node: NodeId,
    args: &[Value],
) -> swiftforge_js::Result<Value> {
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

fn remove_listener(
    state: &Rc<WebState>,
    doc_key: usize,
    node: NodeId,
    args: &[Value],
) -> swiftforge_js::Result<Value> {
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

/// `element.click()`: the trusted click the user would make, bubbling and
/// cancelable, dispatched at the node.
fn dispatch_click(
    interp: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
) -> swiftforge_js::Result<Value> {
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
    let target = wrap_node_keyed(dom, doc_key, node);
    dispatch_without_pump(interp, target, ev).map(|_| Value::Undefined)
}

/// `dispatchEvent(event)`: the wrapper is the target unless the caller passed
/// another node as `this`.
fn dispatch_event(
    interp: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    this: &Value,
    args: &[Value],
) -> swiftforge_js::Result<Value> {
    let ev = args.first().cloned().unwrap_or(Value::Undefined);
    let target = if unwrap_node(this).is_some() {
        this.clone()
    } else {
        wrap_node_keyed(dom, doc_key, node)
    };
    dispatch_without_pump(interp, target, ev)
}

/// A listener returns at its first `await`: a click is a task, and the work it
/// starts runs in later ones. Pumping here would run a long job inside it.
fn dispatch_without_pump(
    interp: &mut dyn swiftforge_js::NativeHost,
    target: Value,
    ev: Value,
) -> swiftforge_js::Result<Value> {
    let previous = interp.set_pump_host_on_await(false);
    let previous_deadline = interp.set_microtask_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(8),
    ));
    let result = interp.dispatch_event(target, ev);
    interp.set_pump_host_on_await(previous);
    interp.set_microtask_deadline(previous_deadline);
    result
}

fn node_tag(ctx: &WebContext, doc_key: usize, node: NodeId) -> String {
    ctx.dom_handle
        .doc(doc_key)
        .borrow()
        .node(node)
        .tag()
        .unwrap_or("")
        .to_string()
}

fn is_document(ctx: &WebContext, doc_key: usize, node: NodeId) -> bool {
    ctx.dom_handle.doc(doc_key).borrow().node(node).kind()
        == swiftforge_dom::NodeKind::Document
}

/// `form.submit()`: the request its submit button would make.
fn submit_method(ctx: &WebContext, doc_key: usize, node: NodeId) -> Value {
    let state = ctx.state.clone();
    let dom = ctx.dom_handle.doc(doc_key);
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
        crate::forms::submit(&dom, &state, node);
        Ok(Value::Undefined)
    }))))
}

/// `document.createRange()` and `document.getSelection()`: ranges read the DOM
/// the page already has, and the Selection is the one object the state keeps,
/// so `document` and `window` return the same value.
fn document_range_method(ctx: &WebContext, doc_key: usize, key: &str) -> Option<Value> {
    match key {
        "getSelection" => {
            let host: Rc<dyn swiftforge_selection::Host> = ctx.state.clone();
            Some(Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| Ok(swiftforge_selection::current_selection(&host, doc_key)),
            )))))
        }
        "createRange" => {
            let host: Rc<dyn swiftforge_selection::Host> = ctx.state.clone();
            Some(Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| Ok(swiftforge_selection::create_range(&host, doc_key)),
            )))))
        }
        _ => None,
    }
}

/// `template.content`: a fresh fragment holding a copy of the template's
/// children, so the page can clone it without touching the template.
fn template_content(ctx: &WebContext, doc_key: usize, node: NodeId) -> Value {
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
    wrap_node_keyed(&dom, doc_key, frag_id)
}

fn owner_document(ctx: &WebContext, doc_key: usize) -> Value {
    let dom = ctx.dom_handle.doc(doc_key);
    let root = dom.borrow().root();
    wrap_node_keyed(&dom, doc_key, root)
}

/// `body`, `head`, `documentElement`, `currentScript` and `readyState` on a
/// document node.
fn document_node_prop(ctx: &WebContext, doc_key: usize, key: &str) -> Option<Value> {
    match key {
        "body" | "head" => {
            let dom = ctx.dom_handle.doc(doc_key);
            let b = find_tag(&dom.borrow(), key);
            Some(
                b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                    .unwrap_or(Value::Null),
            )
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
            Some(
                b.map(|n| wrap_node_keyed(&dom, doc_key, n))
                    .unwrap_or(Value::Null),
            )
        }
        "currentScript" => {
            let dom = ctx.dom_handle.doc(doc_key);
            Some(match ctx.state.current_script.get() {
                Some(id) if doc_key == 0 => wrap_node_keyed(&dom, doc_key, id),
                _ => Value::Null,
            })
        }
        "readyState" => Some(Value::string("complete")),
        "fullscreenElement" => Some(swiftforge_device::fullscreen::element(&ctx.state, doc_key)),
        "fullscreenEnabled" => Some(Value::Bool(true)),
        "exitFullscreen" => Some(swiftforge_device::fullscreen::exit(&ctx.state, doc_key)),
        "pictureInPictureEnabled" => Some(Value::Bool(true)),
        "pictureInPictureElement" => Some(swiftforge_device::picture_in_picture::element(
            &ctx.state, doc_key,
        )),
        "exitPictureInPicture" => Some(swiftforge_device::picture_in_picture::exit(
            &ctx.state, doc_key,
        )),
        _ => None,
    }
}

/// A custom element's instance property, which wins over the wrapper's own.
fn custom_instance_prop(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    key: &str,
) -> Option<Value> {
    let inst = ctx
        .state
        .custom_instances
        .borrow()
        .get(&(doc_key, node))
        .cloned()?;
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
    None
}
