use super::*;

/// Construct an event object.
pub fn make_event(ty: &str, options: &Value, class: &str) -> Value {
    let ev = Value::Object(Rc::new(RefCell::new(Object::new(class))));
    ev.as_object().borrow_mut().set("type", Value::string(ty));
    ev.as_object().borrow_mut().set("bubbles", Value::Bool(get_bool(options, "bubbles").unwrap_or(false)));
    ev.as_object().borrow_mut().set("cancelable", Value::Bool(get_bool(options, "cancelable").unwrap_or(false)));
    ev.as_object().borrow_mut().set("target", Value::Null);
    ev.as_object().borrow_mut().set("currentTarget", Value::Null);
    ev.as_object().borrow_mut().set("defaultPrevented", Value::Bool(false));
    ev.as_object().borrow_mut().set("timeStamp", Value::Number(0.0));
    // copy known option keys
    for key in ["detail", "key", "keyCode", "which", "code", "clientX", "clientY", "screenX", "screenY", "button", "deltaX", "deltaY", "deltaZ", "deltaMode", "data", "inputType", "composed"] {
        if let Some(v) = get_opt(options, key) { ev.as_object().borrow_mut().set(key, v); }
    }
    ev
}

pub(crate) fn get_opt(o: &Value, key: &str) -> Option<Value> {
    if let Value::Object(obj) = o { obj.borrow().get(key).cloned() } else { None }
}
pub(crate) fn get_bool(o: &Value, key: &str) -> Option<bool> { get_opt(o, key).map(|v| v.is_truthy()) }

/// Event constructor global.
pub fn event_ctor(class: &str) -> Value {
    let class = class.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
        let options = args.get(1).cloned().unwrap_or(Value::Undefined);
        let ev = make_event(&ty, &options, &class);
        // `new CustomEvent(type, {detail})`
        if class == "CustomEvent" { if let Some(d) = get_opt(&options, "detail") { ev.as_object().borrow_mut().set("detail", d); } }
        // initEvent method
        ev.as_object().borrow_mut().set("initEvent", Value::Function(Rc::new(Function::Native(Box::new(|_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            t.as_object().borrow_mut().set("type", Value::string(ty));
            t.as_object().borrow_mut().set("bubbles", Value::Bool(a.get(1).map(|v| v.is_truthy()).unwrap_or(false)));
            t.as_object().borrow_mut().set("cancelable", Value::Bool(a.get(2).map(|v| v.is_truthy()).unwrap_or(false)));
            Ok(Value::Undefined)
        })))));
        ev.as_object().borrow_mut().set("preventDefault", Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| { t.as_object().borrow_mut().set("defaultPrevented", Value::Bool(true)); Ok(Value::Undefined) })))));
        ev.as_object().borrow_mut().set("stopPropagation", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        ev.as_object().borrow_mut().set("stopImmediatePropagation", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        Ok(ev)
    }))))
}

pub(crate) fn find_tag(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root()).into_iter().find(|&id| d.node(id).tag() == Some(tag))
}

/// Convenience: the DOM node class tag, re-exported.
#[allow(dead_code)]
pub const NODE_CLASS: &str = DOM_NODE_CLASS;

pub(crate) fn values_match(a: &swiftforge_js::Value, b: &swiftforge_js::Value) -> bool {
    use swiftforge_js::Value;
    match (a, b) {
        (Value::Function(fa), Value::Function(fb)) => std::rc::Rc::as_ptr(fa) == std::rc::Rc::as_ptr(fb),
        (Value::Object(oa), Value::Object(ob)) => std::rc::Rc::as_ptr(oa) == std::rc::Rc::as_ptr(ob),
        _ => a.to_string() == b.to_string(),
    }
}

/// Qualified attribute name carried by an attribute-mutating DOM method.
pub(crate) fn attribute_name_of(method: &str, args: &[Value]) -> String {
    let idx = if matches!(method, "setAttributeNS" | "removeAttributeNS") { 1 } else { 0 };
    args.get(idx).map(|v| v.to_string()).unwrap_or_default()
}

/// Index of the value argument for a `setAttribute*` call.
pub(crate) fn attribute_value_index(method: &str) -> usize {
    if method == "setAttributeNS" { 2 } else { 1 }
}

/// `(addedNodes, removedNodes)` implied by a childList-mutating method.
pub(crate) fn child_changes(method: &str, args: &[Value], this: &Value) -> (Vec<Value>, Vec<Value>) {
    let nodes = |vs: &[Value]| -> Vec<Value> {
        vs.iter().filter(|v| matches!(v, Value::Object(_))).cloned().collect()
    };
    match method {
        "appendChild" | "insertBefore" => (nodes(&args[..1.min(args.len())]), Vec::new()),
        "append" | "prepend" => (nodes(args), Vec::new()),
        "replaceChildren" => (nodes(args), Vec::new()),
        "replaceChild" => (
            nodes(&args[..1.min(args.len())]),
            nodes(&args[1..2.min(args.len())]),
        ),
        "removeChild" => (Vec::new(), nodes(&args[..1.min(args.len())])),
        "remove" => (Vec::new(), vec![this.clone()]),
        "replaceWith" => (nodes(args), vec![this.clone()]),
        _ => (Vec::new(), Vec::new()),
    }
}
