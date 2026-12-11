use super::*;

/// `"childList" | "attributes" | "characterData"` for a record.
pub(crate) fn record_type(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("type")
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The record's target node, if it carries one.
pub(crate) fn record_target(record: &Value) -> Option<Rc<std::cell::RefCell<crate::value::Object>>> {
    match record.as_object().borrow().get("target").cloned() {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    }
}

pub(crate) fn record_attr_name(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("attributeName")
        .and_then(|v| match v {
            Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or_default()
}

/// Ancestor node ids of the record's target (nearest first).
pub(crate) fn record_ancestors(record: &Value) -> Vec<String> {
    match record.as_object().borrow().get("ancestors").cloned() {
        Some(Value::Object(anc)) if anc.borrow().is_array => {
            anc.borrow().elements.iter().map(|x| x.to_string()).collect()
        }
        _ => Vec::new(),
    }
}

pub(crate) fn entry_flag(entry: &Value, key: &str) -> bool {
    match entry {
        Value::Object(o) => o.borrow().get(key).map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    }
}

/// `(nodeId, docKey)` identity of a wrapped DOM node.
pub(crate) fn node_identity(o: &Rc<std::cell::RefCell<crate::value::Object>>) -> Option<(String, String)> {
    let b = o.borrow();
    let id = b.get("__nodeId")?.to_string();
    let doc = b.get("__docKey").map(|v| v.to_string()).unwrap_or_default();
    Some((id, doc))
}

pub(crate) fn same_node(a: &Rc<std::cell::RefCell<crate::value::Object>>, b: &Rc<std::cell::RefCell<crate::value::Object>>) -> bool {
    match (node_identity(a), node_identity(b)) {
        (Some(x), Some(y)) => x == y,
        _ => Rc::as_ptr(a) == Rc::as_ptr(b),
    }
}

/// Does a single `observe()` entry accept this record?
pub(crate) fn entry_accepts(
    entry: &Value,
    rtype: &str,
    rec_target: &Option<Rc<std::cell::RefCell<crate::value::Object>>>,
    attr_name: &str,
    ancestors: &[String],
) -> bool {
    let Value::Object(e) = entry else { return false };
    let e = e.borrow();

    // Record type must be enabled.
    let enabled = match rtype {
        "childList" => e.get("childList").map(|v| v.is_truthy()).unwrap_or(false),
        "attributes" => e.get("attributes").map(|v| v.is_truthy()).unwrap_or(false),
        "characterData" => e.get("characterData").map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    };
    if !enabled {
        return false;
    }

    // Target must be the observed node, or a descendant of it when subtree.
    let Some(Value::Object(target)) = e.get("target").cloned() else {
        return false;
    };
    let Some(rec_target) = rec_target.clone() else { return false };
    if !same_node(&target, &rec_target) {
        if !e.get("subtree").map(|v| v.is_truthy()).unwrap_or(false) {
            return false;
        }
        let Some(target_id) = target.borrow().get("__nodeId").map(|v| v.to_string()) else {
            return false;
        };
        if !ancestors.iter().any(|a| *a == target_id) {
            return false;
        }
    }

    // `attributeFilter` narrows which attribute names are reported.
    if rtype == "attributes" {
        if let Some(Value::Object(filter)) = e.get("attributeFilter").cloned() {
            if filter.borrow().is_array && !filter.borrow().elements.is_empty() {
                let matched = filter
                    .borrow()
                    .elements
                    .iter()
                    .any(|x| x.to_string() == attr_name);
                if !matched {
                    return false;
                }
            }
        }
    }

    true
}

/// Copy `record` for one observer, blanking `oldValue` unless it was requested.
pub(crate) fn record_for_observer(record: &Value, wants_old: bool) -> Value {
    let Value::Object(src) = record else { return record.clone() };
    let out = Value::object();
    {
        let s = src.borrow();
        let mut d = out.as_object().borrow_mut();
        for (k, v) in s.ordered() {
            d.set(&k, v);
        }
        if !wants_old {
            d.set("oldValue", Value::Null);
        }
    }
    out
}

/// The document that registered `observer`, from its `_page` stamp.
pub(crate) fn observer_page(observer: &Value) -> usize {
    match observer {
        Value::Object(o) => match o.borrow().get("_page") {
            Some(Value::Number(n)) => *n as usize,
            _ => 0,
        },
        _ => 0,
    }
}

/// Put a callback back in the pending list, for a document this drain is not
/// serving (a frame's callback, drained by its parent).
pub(crate) fn requeue_pending_observer(observer: Value) {
    PENDING_MUTATION_OBSERVERS.with(|p| p.borrow_mut().push(observer));
}

/// Drop every registered observer and every callback still queued.
///
/// The registry is per thread, and a page load reuses the same `docKey` and
/// node ids. Without this call the previous page's observer matches the new
/// page's node and its callback runs inside the new page's interpreter, where
/// the view it holds no longer exists (a `TypeError: undefined is not a
/// function` inside the library's own observer flush). One page per thread is
/// the engine's shape, so a load is the boundary: the host calls this when it
/// builds a page, next to the focus and wrapper resets.
pub fn clear_mutation_observers() {
    MUTATION_OBSERVERS.with(|m| m.borrow_mut().clear());
    PENDING_MUTATION_OBSERVERS.with(|p| p.borrow_mut().clear());
}

/// Drain the observers queued for a callback and return them.
pub fn take_pending_mutation_callbacks() -> Vec<Value> {
    PENDING_MUTATION_OBSERVERS.with(|p| p.borrow_mut().drain(..).collect())
}

/// Drain an observer's queued records into a fresh array (leaving it empty).
pub fn take_observer_records(obs: &Value) -> Vec<Value> {
    if let Value::Object(obj) = obs {
        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            return r.borrow_mut().elements.drain(..).collect();
        }
    }
    Vec::new()
}


/// Turn a Rust `Error` into a throwable JS error value (`e.name`, `e.message`).
///
/// The value carries the `Error` class and, when the global scope has a
/// constructor for its kind, that constructor's prototype — so an error the
/// engine raises is `instanceof TypeError` and `instanceof Error` exactly like
/// a constructed one. A DOM-only name (`QuotaExceededError`) has no
/// constructor to ask and keeps the class's prototype.
pub(crate) fn error_as_value(e: &Error, it: &Interpreter) -> Value {
    let (name, message) = match e.message.split_once(':') {
        // `QuotaExceededError` is a DOM exception rather than a core JS error,
        // but it reaches a page the same way: a native refusal must stay
        // catchable and keep its `name`, which is what pages test.
        Some((n, rest))
            if matches!(
                n,
                "TypeError"
                    | "RangeError"
                    | "ReferenceError"
                    | "SyntaxError"
                    | "EvalError"
                    | "URIError"
                    | "QuotaExceededError"
                    // DOM exceptions pages test by name (`Range.setStart` past
                    // the node, `Selection.getRangeAt` with no range).
                    | "IndexSizeError"
                    | "NotFoundError"
                    | "WrongDocumentError"
            ) =>
        {
            (n.to_string(), rest.trim().to_string())
        }
        _ => ("Error".to_string(), e.message.clone()),
    };
    let o = Value::object();
    o.as_object().borrow_mut().set("name", Value::string(name.clone()));
    o.as_object().borrow_mut().set("message", Value::string(message.clone()));
    o.as_object().borrow_mut().set("stack", Value::string(format!("{}: {}", name, message)));
    // The class `Object.prototype.toString` reads; no separate `class` property
    // (JS errors have none). The prototype then names the kind, as the
    // constructor of that kind stamps it, so `instanceof` agrees with a
    // constructed error.
    o.as_object().borrow_mut().class = "Error".to_string();
    o.as_object().borrow_mut().proto =
        it.global.borrow().get(&name).and_then(|ctor| fn_proto_get(&ctor));
    o
}
