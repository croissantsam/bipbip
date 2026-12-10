//! `Element.removeAttributeNode(attr)` and `setAttributeNode(attr)`.
//!
//! An `Attr` here is the object `element.attributes` hands out
//! (`{name, value, nodeName, nodeValue}`), so these two calls read `name` and
//! `value` from it and answer the `Attr` they replaced.
//!
//! CodeMirror's line synchroniser reuses a line node by emptying it first:
//! `while (node.attributes.length) node.removeAttributeNode(node.attributes[0])`.
//! Without the call the editor threw inside `sync` on every reused line.

use std::rc::Rc;

use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_js::{Error, Function, Value};

use super::DOMHandle;

/// `element.attributes`: a `NamedNodeMap` with `length`, `item(i)` and an
/// indexed `Attr` per attribute. A custom-element upgrade copies an element's
/// attributes onto its replacement through this map.
pub(crate) fn attributes_map(d: &Document, node: NodeId) -> Value {
    let attrs: Vec<(String, String)> = d
        .node(node)
        .attributes()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let map = Value::object();
    for (i, (k, v)) in attrs.iter().enumerate() {
        map.as_object()
            .borrow_mut()
            .set(&i.to_string(), attr_value(k, v));
    }
    map.as_object()
        .borrow_mut()
        .set("length", Value::Number(attrs.len() as f64));
    let captured = map.clone();
    map.as_object().borrow_mut().set(
        "item",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
            let idx = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
            Ok(captured
                .as_object()
                .borrow()
                .get(&idx.to_string())
                .cloned()
                .unwrap_or(Value::Null))
        })))),
    );
    map
}

/// Read one field of an `Attr` object as text.
fn field(attr: &Value, key: &str) -> Option<String> {
    match attr {
        Value::Object(o) => o.borrow().get(key).map(|v| v.to_string()),
        _ => None,
    }
}

/// The `Attr` shape `element.attributes` exposes, again after a removal.
fn attr_value(name: &str, value: &str) -> Value {
    let attr = Value::object();
    {
        let mut b = attr.as_object().borrow_mut();
        b.set("name", Value::string(name));
        b.set("value", Value::string(value));
        b.set("nodeName", Value::string(name));
        b.set("nodeValue", Value::string(value));
    }
    attr
}

/// Answer the two `Attr` calls, or `None` when `method` is another name.
pub(crate) fn dispatch(
    handle: &DOMHandle,
    doc_key: usize,
    node: NodeId,
    method: &str,
    args: &[Value],
) -> Option<Result<Value, Error>> {
    if method != "removeAttributeNode" && method != "setAttributeNode" {
        return None;
    }
    let dom = handle.doc(doc_key);
    if dom.borrow().node(node).kind() != NodeKind::Element {
        return None;
    }
    let attr = args.first().cloned().unwrap_or(Value::Undefined);
    let Some(name) = field(&attr, "name") else {
        return Some(Err(Error::new(
            "TypeError: the argument is not an Attr from this element",
        )));
    };
    let new_value = field(&attr, "value").unwrap_or_default();
    let mut d = dom.borrow_mut();
    let previous = d.node(node).attributes().get(&name).map(str::to_string);
    if method == "removeAttributeNode" {
        let Some(old) = previous else {
            return Some(Err(Error::new(format!(
                "NotFoundError: the element has no {name} attribute"
            ))));
        };
        d.node_mut(node).attributes_mut().remove(&name);
        return Some(Ok(attr_value(&name, &old)));
    }
    d.node_mut(node).attributes_mut().set(name.clone(), new_value);
    Some(Ok(match previous {
        Some(old) => attr_value(&name, &old),
        None => Value::Null,
    }))
}
