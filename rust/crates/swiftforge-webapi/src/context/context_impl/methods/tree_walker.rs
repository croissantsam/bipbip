//! `document.createTreeWalker` and the `nextNode`/`previousNode` it answers.
//!
//! The walk is live: a caller may move `currentNode` to a node in another tree
//! (lit-html points it at a detached template's content), and the next node is
//! then found from there. A walk stops at the top of the tree `currentNode`
//! lives in and never yields one of its ancestors.

use super::super::super::*;
use super::super::pump::{tree_next, tree_prev};

use crate::dom::SharedDom;

pub(super) fn dispatch(
    ctx: &WebContext,
    doc_key: usize,
    method: &str,
    args: &[Value],
) -> Option<swiftforge_js::Result<Value>> {
    if method != "createTreeWalker" {
        return None;
    }
    let root_val = args.first().cloned().unwrap_or(Value::Null);
    let filter = args.get(2).cloned().unwrap_or(Value::Undefined);
    // `whatToShow` is a bitmask (1 = elements, 4 = text, 128 = comment; 8 is a
    // processing instruction). Lit's template parser walks with 129 (elements
    // and comments), and its child markers are comments.
    let whats = args.get(1).map(|v| v.to_number()).unwrap_or(1.0) as u32;
    let dom = ctx.dom_handle.doc(doc_key);
    Some(Ok(walker_value(&dom, doc_key, root_val, filter, whats)))
}

fn walker_value(
    dom: &SharedDom,
    doc_key: usize,
    root_val: Value,
    filter: Value,
    whats: u32,
) -> Value {
    let walker = Value::object();
    if let Value::Object(o) = &walker {
        o.borrow_mut().set("currentNode", root_val.clone());
        o.borrow_mut().set("root", root_val);
        o.borrow_mut().set("whatToShow", Value::Number(whats as f64));
        o.borrow_mut()
            .set("nextNode", direction(dom, doc_key, whats, filter.clone(), true));
        o.borrow_mut()
            .set("previousNode", direction(dom, doc_key, whats, filter, false));
    }
    walker
}

fn direction(
    dom: &SharedDom,
    doc_key: usize,
    whats: u32,
    filter: Value,
    forward: bool,
) -> Value {
    let dom = dom.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it, this, _a| {
            if forward {
                next_node(it, &dom, doc_key, whats, &filter, &this)
            } else {
                previous_node(it, &dom, doc_key, whats, &filter, &this)
            }
        },
    ))))
}

fn current_node(this: &Value) -> Option<Value> {
    match this {
        Value::Object(o) => o.borrow().get("currentNode").cloned(),
        _ => None,
    }
}

fn set_current_node(this: &Value, value: Value) {
    if let Value::Object(o) = this {
        o.borrow_mut().set("currentNode", value);
    }
}

/// Every ancestor of `start`, up to the root of its tree.
fn ancestors_of(dom: &SharedDom, start: NodeId) -> Vec<NodeId> {
    let mut ancestors: Vec<NodeId> = Vec::new();
    let d = dom.borrow();
    let mut n = d.node(start).parent();
    while let Some(p) = n {
        ancestors.push(p);
        n = d.node(p).parent();
    }
    ancestors
}

/// Whether `whatToShow` lets this node through.
fn visible(dom: &SharedDom, id: NodeId, whats: u32) -> bool {
    let d = dom.borrow();
    match d.node(id).kind() {
        swiftforge_dom::NodeKind::Element => whats & 1 != 0,
        swiftforge_dom::NodeKind::Text => whats & 4 != 0,
        swiftforge_dom::NodeKind::Comment => whats & 128 != 0,
        _ => true,
    }
}

/// The node filter's answer; a filter that throws accepts, as the DOM says.
fn accepted(
    it: &mut dyn swiftforge_js::NativeHost,
    filter: &Value,
    node: &Value,
) -> bool {
    if matches!(filter, Value::Undefined | Value::Null) {
        return true;
    }
    match it.invoke(Value::Undefined, filter.clone(), vec![node.clone()]) {
        Ok(v) => v.is_truthy(),
        Err(_) => true,
    }
}

fn next_node(
    it: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    doc_key: usize,
    whats: u32,
    filter: &Value,
    this: &Value,
) -> swiftforge_js::Result<Value> {
    let Some(mut id) = current_node(this).and_then(|cur| crate::dom::unwrap_node(&cur)) else {
        return Ok(Value::Null);
    };
    let ancestors = ancestors_of(dom, id);
    loop {
        let next = {
            let d = dom.borrow();
            tree_next(&d, id)
        };
        let Some(next) = next else {
            set_current_node(this, Value::Null);
            return Ok(Value::Null);
        };
        id = next;
        if ancestors.contains(&id) {
            // Climbed past the end of this tree.
            set_current_node(this, Value::Null);
            return Ok(Value::Null);
        }
        if !visible(dom, id, whats) {
            continue;
        }
        let node = wrap_node_keyed(dom, doc_key, id);
        if accepted(it, filter, &node) {
            set_current_node(this, node.clone());
            return Ok(node);
        }
    }
}

fn previous_node(
    it: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    doc_key: usize,
    whats: u32,
    filter: &Value,
    this: &Value,
) -> swiftforge_js::Result<Value> {
    let Some(mut id) = current_node(this).and_then(|cur| crate::dom::unwrap_node(&cur)) else {
        return Ok(Value::Null);
    };
    // Stepping back stops at the top of the tree: an ancestor of the current
    // node is not "previous", it is where the walk came from. `currentNode`
    // then stays on the node it was, as the specification says.
    let ancestors = ancestors_of(dom, id);
    loop {
        let prev = {
            let d = dom.borrow();
            tree_prev(&d, id)
        };
        let Some(prev) = prev else {
            return Ok(Value::Null);
        };
        id = prev;
        if ancestors.contains(&id) {
            return Ok(Value::Null);
        }
        if !visible(dom, id, whats) {
            continue;
        }
        let node = wrap_node_keyed(dom, doc_key, id);
        if accepted(it, filter, &node) {
            set_current_node(this, node.clone());
            return Ok(node);
        }
    }
}
