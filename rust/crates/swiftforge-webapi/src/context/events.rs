use super::*;

/// Milliseconds since the engine started: the clock `event.timeStamp` reads.
/// A monotonic, non-decreasing number, as in a browser's time origin.
fn now_ms() -> f64 {
    thread_local! {
        static START: std::time::Instant = std::time::Instant::now();
    }
    START.with(|s| s.elapsed().as_secs_f64() * 1000.0)
}

/// Construct an event object.
pub fn make_event(ty: &str, options: &Value, class: &str) -> Value {
    let ev = Value::Object(Rc::new(RefCell::new(Object::new(class))));
    fill_event(&ev, ty, options, class);
    ev
}

/// Put the fields and methods of an event on an existing object. A class that
/// extends `Event` calls its constructor with the instance as `this`, so the
/// base has to initialise that instance instead of building another one.
fn fill_event(ev: &Value, ty: &str, options: &Value, class: &str) {
    ev.as_object().borrow_mut().set("type", Value::string(ty));
    ev.as_object().borrow_mut().set(
        "bubbles",
        Value::Bool(get_bool(options, "bubbles").unwrap_or(false)),
    );
    ev.as_object().borrow_mut().set(
        "cancelable",
        Value::Bool(get_bool(options, "cancelable").unwrap_or(false)),
    );
    ev.as_object().borrow_mut().set("target", Value::Null);
    ev.as_object()
        .borrow_mut()
        .set("currentTarget", Value::Null);
    ev.as_object()
        .borrow_mut()
        .set("defaultPrevented", Value::Bool(false));
    ev.as_object()
        .borrow_mut()
        .set("eventPhase", Value::Number(0.0));
    ev.as_object()
        .borrow_mut()
        .set("timeStamp", Value::Number(now_ms()));
    // An event a script constructs is not the browser's: `isTrusted` is false
    // and stays false (the host sets it true on the events it raises itself).
    ev.as_object()
        .borrow_mut()
        .set("isTrusted", Value::Bool(false));
    // The path of the dispatch that is running; empty outside one.
    ev.as_object()
        .borrow_mut()
        .set("__path", Value::array(Vec::new()));
    // copy known option keys
    for key in [
        "detail",
        "key",
        "keyCode",
        "which",
        "code",
        "clientX",
        "clientY",
        "screenX",
        "screenY",
        "button",
        "deltaX",
        "deltaY",
        "deltaZ",
        "deltaMode",
        "data",
        "inputType",
        "composed",
    ] {
        if let Some(v) = get_opt(options, key) {
            ev.as_object().borrow_mut().set(key, v);
        }
    }
    install_event_methods(&ev);
    // `document.createEvent("CustomEvent")` (and the other interface names,
    // plural or not) hands back an object that only knows the matching legacy
    // init method; the same names install that initialiser here.
    match class {
        "CustomEvent" => set_init_method(&ev, "initCustomEvent", &["detail"]),
        "KeyboardEvent" => set_init_method(
            &ev,
            "initKeyboardEvent",
            &["view", "key", "location", "keyCode", "charCode", "which"],
        ),
        "MouseEvent" => set_init_method(
            &ev,
            "initMouseEvent",
            &["view", "detail", "screenX", "screenY", "clientX", "clientY", "button", "relatedTarget"],
        ),
        _ => {}
    }
}

/// The legacy `init*Event` initialiser: `type`, `bubbles`, `cancelable`, then
/// the named fields of the interface at their documented argument positions.
fn set_init_method(ev: &Value, name: &str, fields: &[&'static str]) {
    let fields: Vec<&'static str> = fields.to_vec();
    ev.as_object().borrow_mut().set(
        name,
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            let mut b = t.as_object().borrow_mut();
            b.set("type", Value::string(ty));
            b.set("bubbles", Value::Bool(a.get(1).map(|v| v.is_truthy()).unwrap_or(false)));
            b.set("cancelable", Value::Bool(a.get(2).map(|v| v.is_truthy()).unwrap_or(false)));
            // The fields start at the third argument; the ones before the
            // first field are `view` and `detail`, which follow the same rule.
            for (i, field) in fields.iter().enumerate() {
                if let Some(v) = a.get(3 + i) {
                    b.set(field, v.clone());
                }
            }
            Ok(Value::Undefined)
        })))),
    );
}

/// Methods every event object carries, wherever it was built (`new Event`,
/// `createEvent`, a host-raised DOM event).
fn install_event_methods(ev: &Value) {
    ev.as_object().borrow_mut().set(
        "initEvent",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            t.as_object().borrow_mut().set("type", Value::string(ty));
            t.as_object().borrow_mut().set(
                "bubbles",
                Value::Bool(a.get(1).map(|v| v.is_truthy()).unwrap_or(false)),
            );
            t.as_object().borrow_mut().set(
                "cancelable",
                Value::Bool(a.get(2).map(|v| v.is_truthy()).unwrap_or(false)),
            );
            Ok(Value::Undefined)
        })))),
    );
    // `preventDefault` cancels only a cancelable event, and never while a
    // passive listener runs: in both cases the call is silent, as in a browser.
    ev.as_object().borrow_mut().set(
        "preventDefault",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| {
            if let Value::Object(o) = &t {
                let mut b = o.borrow_mut();
                let cancelable = b.get("cancelable").map(|v| v.is_truthy()).unwrap_or(false);
                let passive = b.get("__passive").map(|v| v.is_truthy()).unwrap_or(false);
                if cancelable && !passive {
                    b.set("defaultPrevented", Value::Bool(true));
                }
            }
            Ok(Value::Undefined)
        })))),
    );
    // `composedPath` reports the path of the dispatch being run: target first,
    // then its ancestors in the same tree. Outside a dispatch it is empty.
    ev.as_object().borrow_mut().set(
        "composedPath",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| {
            let path = match &t {
                Value::Object(o) => o.borrow().get("__path").cloned(),
                _ => None,
            };
            Ok(match path {
                Some(v @ Value::Object(_)) => v,
                _ => Value::array(Vec::new()),
            })
        })))),
    );
    // Propagation flags are read back by `event::dispatch_event_value`; the
    // dispatcher resets them when a dispatch starts.
    ev.as_object().borrow_mut().set(
        "stopPropagation",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| {
            if let Value::Object(o) = &t {
                o.borrow_mut().set("__stopped", Value::Bool(true));
            }
            Ok(Value::Undefined)
        })))),
    );
    ev.as_object().borrow_mut().set(
        "stopImmediatePropagation",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| {
            if let Value::Object(o) = &t {
                let mut b = o.borrow_mut();
                b.set("__stopped", Value::Bool(true));
                b.set("__immediate", Value::Bool(true));
            }
            Ok(Value::Undefined)
        })))),
    );
}

pub(crate) fn get_opt(o: &Value, key: &str) -> Option<Value> {
    if let Value::Object(obj) = o {
        obj.borrow().get(key).cloned()
    } else {
        None
    }
}
pub(crate) fn get_bool(o: &Value, key: &str) -> Option<bool> {
    get_opt(o, key).map(|v| v.is_truthy())
}

/// The options `addEventListener` carries in its third argument: a boolean
/// (the capture flag, the DOM's oldest form), or `{capture, once, passive}`.
#[derive(Clone, Copy, Default)]
pub(crate) struct ListenerOptions {
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
}

pub(crate) fn listener_options(arg: Option<&Value>) -> ListenerOptions {
    match arg {
        Some(Value::Bool(b)) => ListenerOptions {
            capture: *b,
            ..ListenerOptions::default()
        },
        Some(v @ Value::Object(_)) => ListenerOptions {
            capture: get_bool(v, "capture").unwrap_or(false),
            once: get_bool(v, "once").unwrap_or(false),
            passive: get_bool(v, "passive").unwrap_or(false),
        },
        _ => ListenerOptions::default(),
    }
}

/// Event constructor global.
pub fn event_ctor(class: &str) -> Value {
    let class = class.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, t, args| {
        let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
        let options = args.get(1).cloned().unwrap_or(Value::Undefined);
        // `class MyEvent extends Event { constructor() { super(type, init) } }`
        // passes the instance as `this`; fill it rather than returning a new one.
        if class == "EventTarget" {
            // A plain target keeps its own listener list: classes that extend
            // `EventTarget` (event buses, stores) register here.
            let obj = if matches!(t, Value::Object(_)) {
                t
            } else {
                Value::object()
            };
            install_event_target_methods(&obj);
            return Ok(obj);
        }
        if matches!(t, Value::Object(_)) {
            // A node wrapper is already an event target; `super()` on an
            // element class must not overwrite its fields.
            let is_node = t
                .as_object()
                .borrow()
                .get("__nodeId")
                .map(|v| !matches!(v, Value::Undefined))
                .unwrap_or(false);
            if is_node {
                return Ok(t);
            }
            fill_event(&t, &ty, &options, &class);
            return Ok(t);
        }
        Ok(make_event(&ty, &options, &class))
    }))))
}

pub(crate) fn find_tag(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root())
        .into_iter()
        .find(|&id| d.node(id).tag() == Some(tag))
}

/// Convenience: the DOM node class tag, re-exported.
#[allow(dead_code)]
pub const NODE_CLASS: &str = DOM_NODE_CLASS;

pub(crate) fn values_match(a: &swiftforge_js::Value, b: &swiftforge_js::Value) -> bool {
    use swiftforge_js::Value;
    match (a, b) {
        (Value::Function(fa), Value::Function(fb)) => {
            std::rc::Rc::as_ptr(fa) == std::rc::Rc::as_ptr(fb)
        }
        (Value::Object(oa), Value::Object(ob)) => {
            std::rc::Rc::as_ptr(oa) == std::rc::Rc::as_ptr(ob)
        }
        _ => a.to_string() == b.to_string(),
    }
}

/// Qualified attribute name carried by an attribute-mutating DOM method.
pub(crate) fn attribute_name_of(method: &str, args: &[Value]) -> String {
    let idx = if matches!(method, "setAttributeNS" | "removeAttributeNS") {
        1
    } else {
        0
    };
    args.get(idx).map(|v| v.to_string()).unwrap_or_default()
}

/// Index of the value argument for a `setAttribute*` call.
pub(crate) fn attribute_value_index(method: &str) -> usize {
    if method == "setAttributeNS" {
        2
    } else {
        1
    }
}

/// `(addedNodes, removedNodes)` implied by a childList-mutating method.
pub(crate) fn child_changes(
    method: &str,
    args: &[Value],
    this: &Value,
) -> (Vec<Value>, Vec<Value>) {
    let nodes = |vs: &[Value]| -> Vec<Value> {
        vs.iter()
            .filter(|v| matches!(v, Value::Object(_)))
            .cloned()
            .collect()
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

/// Give a plain object the `EventTarget` surface: a listener list plus
/// `addEventListener`, `removeEventListener` and `dispatchEvent`. Lit's
/// reactive base and TodoMVC-style stores extend `EventTarget` directly.
fn install_event_target_methods(target: &Value) {
    target
        .as_object()
        .borrow_mut()
        .set("__listeners", Value::array(Vec::new()));

    target.as_object().borrow_mut().set(
        "addEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = a.get(1).cloned().unwrap_or(Value::Undefined);
            let capture = a.get(2).map(|v| v.is_truthy()).unwrap_or(false);
            if let Value::Object(o) = &t {
                if let Some(Value::Object(list)) = o.borrow().get("__listeners").cloned() {
                    list.borrow_mut().elements.push(Value::array(vec![
                        Value::string(ty),
                        cb,
                        Value::Bool(capture),
                    ]));
                }
            }
            Ok(Value::Undefined)
        })))),
    );

    target.as_object().borrow_mut().set(
        "removeEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = a.get(1).cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &t {
                if let Some(Value::Object(list)) = o.borrow().get("__listeners").cloned() {
                    let mut b = list.borrow_mut();
                    b.elements.retain(|entry| {
                        let Some(Value::Object(e)) = Some(entry) else {
                            return false;
                        };
                        let ty_ok = e
                            .borrow()
                            .elements
                            .first()
                            .map(|v| v.to_string() == ty)
                            .unwrap_or(false);
                        let cb_ok = e
                            .borrow()
                            .elements
                            .get(1)
                            .map(|v| values_match(v, &cb))
                            .unwrap_or(false);
                        !(ty_ok && cb_ok)
                    });
                }
            }
            Ok(Value::Undefined)
        })))),
    );

    target.as_object().borrow_mut().set(
        "dispatchEvent",
        Value::Function(Rc::new(Function::Native(Box::new(|it, t, a| {
            let ev = a.first().cloned().unwrap_or(Value::Undefined);
            let ty = match &ev {
                Value::Object(o) => o
                    .borrow()
                    .get("type")
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                v => v.to_string(),
            };
            let entries = match &t {
                Value::Object(o) => match o.borrow().get("__listeners").cloned() {
                    Some(Value::Object(list)) => list.borrow().elements.clone(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            if let Value::Object(o) = &ev {
                let mut b = o.borrow_mut();
                b.set("target", t.clone());
                b.set("currentTarget", t.clone());
                b.set("eventPhase", Value::Number(2.0));
            }
            for entry in entries {
                let Value::Object(e) = &entry else { continue };
                let (name, cb) = {
                    let b = e.borrow();
                    (
                        b.elements.first().map(|v| v.to_string()).unwrap_or_default(),
                        b.elements.get(1).cloned().unwrap_or(Value::Undefined),
                    )
                };
                if name != ty {
                    continue;
                }
                // Same rule as a DOM node: a function, or an object whose
                // `handleEvent` runs with the object as `this`.
                let (this_arg, callback) = if matches!(cb, Value::Function(_)) {
                    (t.clone(), cb)
                } else {
                    let handler = it
                        .host_get_member(&cb, "handleEvent")
                        .unwrap_or(Value::Undefined);
                    if !matches!(handler, Value::Function(_)) {
                        continue;
                    }
                    (cb, handler)
                };
                let _ = it.invoke(this_arg, callback, vec![ev.clone()]);
            }
            if let Value::Object(o) = &ev {
                let mut b = o.borrow_mut();
                b.set("currentTarget", Value::Null);
                b.set("eventPhase", Value::Number(0.0));
            }
            let prevented = match &ev {
                Value::Object(o) => o
                    .borrow()
                    .get("defaultPrevented")
                    .map(|v| v.is_truthy())
                    .unwrap_or(false),
                _ => false,
            };
            Ok(Value::Bool(!prevented))
        })))),
    );
}
