//! The `EventTarget` half a message-carrying object needs.
//!
//! `WebSocket` and `Worker` are not DOM nodes: they are plain JS objects that
//! receive events later, from a host thread or from another realm. A page wires
//! them the way it wires any target — `ws.onmessage = fn`, or
//! `ws.addEventListener("message", fn)` — so both forms have to work on an
//! object the DOM does not own.
//!
//! The listeners live here, in one thread-local list keyed by a number stamped
//! on the object (`__sfTarget`), not on the object itself. A callback can be a
//! closure the interpreter owns, and a hidden property holding it would keep it
//! alive after `removeEventListener`; a list this module controls can drop it.
//! Every read and write happens on the page's own thread, so the list needs no
//! lock.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

thread_local! {
    /// `(target id, event type, callback)` for every listener registered on a
    /// host object, in registration order.
    static LISTENERS: RefCell<Vec<(u64, String, Value)>> = const { RefCell::new(Vec::new()) };
    static NEXT_TARGET: Cell<u64> = const { Cell::new(1) };
}

/// The id stamped on `target`, or `None` when it is not an object.
fn target_id(target: &Value) -> Option<u64> {
    match target {
        Value::Object(o) => o
            .borrow()
            .get("__sfTarget")
            .map(|v| v.to_number() as u64),
        _ => None,
    }
}

/// Make `target` an `EventTarget`: `addEventListener`, `removeEventListener`
/// and `dispatchEvent`, plus the `on<type>` attributes a page assigns.
pub(crate) fn install_event_target(target: &Value) {
    let Value::Object(object) = target else {
        return;
    };
    let id = NEXT_TARGET.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    });
    object.borrow_mut().set("__sfTarget", Value::Number(id as f64));

    let object_for_add = target.clone();
    object.borrow_mut().set(
        "addEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
                if !matches!(callback, Value::Function(_)) {
                    return Ok(Value::Undefined);
                }
                if let Some(id) = target_id(&object_for_add) {
                    LISTENERS.with(|l| l.borrow_mut().push((id, ty, callback)));
                }
                Ok(Value::Undefined)
            },
        )))),
    );

    let object_for_remove = target.clone();
    object.borrow_mut().set(
        "removeEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
                if let Some(id) = target_id(&object_for_remove) {
                    LISTENERS.with(|l| {
                        l.borrow_mut().retain(|(tid, t, cb)| {
                            !(*tid == id && *t == ty && same_callback(cb, &callback))
                        })
                    });
                }
                Ok(Value::Undefined)
            },
        )))),
    );

    let object_for_dispatch = target.clone();
    object.borrow_mut().set(
        "dispatchEvent",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it, _this, args| {
                let event = args.first().cloned().unwrap_or(Value::Undefined);
                let ty = match &event {
                    Value::Object(o) => o
                        .borrow()
                        .get("type")
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                if ty.is_empty() {
                    return Ok(Value::Bool(true));
                }
                dispatch_object(it, &object_for_dispatch, &ty, event)?;
                Ok(Value::Bool(true))
            },
        )))),
    );
}

/// Whether two callbacks are the same one: a comparison of the host's function
/// identity, never of their source text.
fn same_callback(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

/// Call the listeners registered for `ty` on `target`, in order, after the
/// `on<ty>` handler attribute — the order a browser uses.
pub(crate) fn dispatch_object(
    it: &mut dyn swiftforge_js::NativeHost,
    target: &Value,
    ty: &str,
    event: Value,
) -> swiftforge_js::Result<()> {
    if let Some(id) = target_id(target) {
        let attribute = match target {
            Value::Object(o) => o.borrow().get(&format!("on{ty}")).cloned(),
            _ => None,
        };
        if let Some(callback @ Value::Function(_)) = attribute {
            it.invoke(target.clone(), callback, vec![event.clone()])?;
        }
        let callbacks: Vec<Value> = LISTENERS.with(|l| {
            l.borrow()
                .iter()
                .filter(|(tid, t, _)| *tid == id && t == ty)
                .map(|(_, _, cb)| cb.clone())
                .collect()
        });
        for callback in callbacks {
            it.invoke(target.clone(), callback, vec![event.clone()])?;
        }
    }
    Ok(())
}

/// A `MessageEvent` for `target`, with its `data` and the fields the API names
/// (`origin`, `lastEventId`). A message does not bubble.
pub(crate) fn message_event(target: &Value, ty: &str, data: Value, origin: &str) -> Value {
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.set("type", Value::string(ty.to_string()));
        e.set("target", target.clone());
        e.set("currentTarget", target.clone());
        e.set("data", data);
        e.set("origin", Value::string(origin.to_string()));
        e.set("lastEventId", Value::string(""));
        e.set("bubbles", Value::Bool(false));
        e.set("cancelable", Value::Bool(false));
        e.set("isTrusted", Value::Bool(true));
    }
    event
}
