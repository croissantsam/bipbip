//! Method calls on a DOM node wrapper.
//!
//! `call_method` only fixes the order in which the families answer: the host's
//! attribute table, the range and form helpers, the listener pair, the two
//! document methods, the tree walker, shadow and import, the interaction
//! methods, and finally the DOM's own mutating path, which describes the change
//! it makes to a `MutationObserver`.

mod mutation;
mod tree_walker;

use super::super::*;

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

    // `Element.removeAttributeNode` / `setAttributeNode`: the `Attr` calls that
    // read the map `element.attributes` builds.
    if let Some(done) =
        crate::dom::attr_node::dispatch(&ctx.dom_handle, doc_key, node, method, &args)
    {
        return Some(done);
    }
    if let Some(done) = range_methods(ctx, doc_key, node, method) {
        return Some(done);
    }
    if let Some(done) = submit_method(ctx, doc_key, node, method) {
        return Some(done);
    }
    if let Some(done) = listener_methods(ctx, doc_key, node, method, &args) {
        return Some(done);
    }
    if let Some(done) = document_methods(method, &args) {
        return Some(done);
    }
    if let Some(done) = tree_walker::dispatch(ctx, doc_key, method, &args) {
        return Some(done);
    }
    if let Some(done) = shadow_and_import(ctx, doc_key, node, method, &args) {
        return Some(done);
    }
    if let Some(done) = interaction_methods(ctx, doc_key, node, method) {
        return Some(done);
    }
    mutation::call_and_describe(ctx, this, node, doc_key, method, args)
}

/// `document.createRange()` and `document.getSelection()`: the range is built
/// here (it reads the same DOM), and the selection is the one the state keeps so
/// `window.getSelection()` returns the same object.
fn range_methods(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
) -> Option<swiftforge_js::Result<Value>> {
    if method != "createRange" && method != "getSelection" {
        return None;
    }
    let is_doc =
        ctx.dom_handle.doc(doc_key).borrow().node(node).kind() == swiftforge_dom::NodeKind::Document;
    if !is_doc {
        return None;
    }
    let host: Rc<dyn swiftforge_selection::Host> = ctx.state.clone();
    if method == "createRange" {
        return Some(Ok(swiftforge_selection::create_range(&host, doc_key)));
    }
    Some(Ok(swiftforge_selection::current_selection(&host, doc_key)))
}

/// `form.submit()`: encode the form and ask the embedder to load it.
fn submit_method(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
) -> Option<swiftforge_js::Result<Value>> {
    if method != "submit" {
        return None;
    }
    let dom = ctx.dom_handle.doc(doc_key);
    let is_form = dom.borrow().node(node).tag() == Some("form");
    if !is_form {
        return None;
    }
    crate::forms::submit(&dom, &ctx.state, node);
    Some(Ok(Value::Undefined))
}

fn listener_methods(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
    args: &[Value],
) -> Option<swiftforge_js::Result<Value>> {
    match method {
        "addEventListener" => {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
            let opts = listener_options(args.get(2));
            ctx.add_handler(doc_key, node, event_type, cb, opts);
            Some(Ok(Value::Undefined))
        }
        "removeEventListener" => {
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
            Some(Ok(Value::Undefined))
        }
        _ => None,
    }
}

/// `document.createEvent` and `document.elementFromPoint`.
fn document_methods(method: &str, args: &[Value]) -> Option<swiftforge_js::Result<Value>> {
    match method {
        // The argument names the interface to build ("Event", "CustomEvent",
        // "KeyboardEvent", "MouseEvents", …); the object answers the legacy
        // initialiser of that interface.
        "createEvent" => {
            let requested = args.first().map(|v| v.to_string()).unwrap_or_default();
            let class = match requested.to_ascii_lowercase().trim_end_matches('s') {
                "customevent" => "CustomEvent",
                "keyboardevent" => "KeyboardEvent",
                "mouseevent" => "MouseEvent",
                _ => "Event",
            };
            Some(Ok(make_event("", &Value::Undefined, class)))
        }
        "elementFromPoint" => Some(Ok(Value::Null)),
        _ => None,
    }
}

/// `document.importNode` and `element.attachShadow`.
fn shadow_and_import(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
    args: &[Value],
) -> Option<swiftforge_js::Result<Value>> {
    match method {
        "importNode" => Some(Ok(import_node(ctx, doc_key, args))),
        "attachShadow" => Some(Ok(attach_shadow(ctx, doc_key, node))),
        _ => None,
    }
}

/// `importNode` returns a detached copy of the node itself (attributes and
/// subtree included), not a fragment of its children.
fn import_node(ctx: &WebContext, doc_key: usize, args: &[Value]) -> Value {
    let src_id = args.first().and_then(crate::dom::unwrap_node);
    let src_key = args
        .first()
        .map(crate::dom::unwrap_doc_key)
        .unwrap_or(doc_key);
    let Some(sid) = src_id else {
        return Value::Null;
    };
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
    wrap_node_keyed(&dom, doc_key, copy)
}

fn attach_shadow(ctx: &WebContext, doc_key: usize, node: NodeId) -> Value {
    let dom = ctx.dom_handle.doc(doc_key);
    let nid = dom.borrow_mut().create_element("#shadow-root");
    dom.borrow_mut().append(node, nid);
    let shadow = wrap_node_keyed(&dom, doc_key, nid);
    ctx.state
        .shadow_roots
        .borrow_mut()
        .insert((doc_key, node), shadow.clone());
    shadow
}

/// `click`, `focus` and `blur`: the mutations the engine performs itself,
/// without running the element's listeners from here.
fn interaction_methods(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
) -> Option<swiftforge_js::Result<Value>> {
    match method {
        // `click` on a checkbox toggles `checked`, tracked as an attribute.
        "click" => {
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
            Some(Ok(Value::Undefined))
        }
        "focus" | "blur" => {
            // `document.activeElement` and `document.hasFocus()` read this; a
            // browser moves focus to the element the call names.
            crate::dom::focus::set_focused(
                doc_key,
                if method == "focus" { Some(node) } else { None },
            );
            Some(Ok(Value::Undefined))
        }
        _ => None,
    }
}
