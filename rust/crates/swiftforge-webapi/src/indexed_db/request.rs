//! IndexedDB requests and the events they fire.
//!
//! An operation finishes in a *later* task, never inside the call that started
//! it. `var request = store.get(1); request.onsuccess = …` only works if the
//! event waits, and `request.onsuccess = …; request.onsuccess = other` keeps the
//! last handler. The engine's timer queue is the task source here, so an IDB
//! event and a `setTimeout(…, 0)` keep the order a page sees, and the page's
//! event loop pumps both the same way.
//!
//! A failure is an `error` event, not a thrown exception: `put` on a full quota
//! answers a request whose `error.name` is `QuotaExceededError`, and a listener
//! assigned after the call still receives it.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebState;

/// The listeners one object's `addEventListener` added, in registration order.
pub(crate) type Listeners = Rc<RefCell<Vec<(String, Value)>>>;

/// Whether two values are the same function, so `removeEventListener` finds the
/// one it was given.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

/// Build a request object with an empty listener list. `source` is the object
/// the operation came from (an object store, an index or the factory).
pub(crate) fn make(source: &Value) -> (Value, Listeners) {
    let request = Value::object();
    let listeners: Listeners = Rc::new(RefCell::new(Vec::new()));
    {
        let mut b = request.as_object().borrow_mut();
        b.set("result", Value::Undefined);
        b.set("error", Value::Null);
        b.set("readyState", Value::string("pending"));
        b.set("source", source.clone());
        b.set("transaction", Value::Null);
    }
    let list = listeners.clone();
    request.as_object().borrow_mut().set(
        "addEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
            if let Some(cb) = args.get(1) {
                list.borrow_mut().push((ty, cb.clone()));
            }
            Ok(Value::Undefined)
        })))),
    );
    let list = listeners.clone();
    request.as_object().borrow_mut().set(
        "removeEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
            if let Some(cb) = args.get(1) {
                list.borrow_mut()
                    .retain(|(registered, handler)| !(registered == &ty && same(handler, cb)));
            }
            Ok(Value::Undefined)
        })))),
    );
    request.as_object().borrow_mut().set(
        "dispatchEvent",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Bool(true))
        })))),
    );
    (request, listeners)
}

/// The error object a failed request carries: `name` and `message`, and a
/// `toString` that reads as a `DOMException` does, so a template string in a
/// page prints `QuotaExceededError: …` and not `[object Object]`.
pub(crate) fn dom_error(name: &str, message: &str) -> Value {
    let error = Value::object();
    {
        let mut b = error.as_object().borrow_mut();
        b.set("name", Value::string(name));
        b.set("message", Value::string(message));
        let text = format!("{name}: {message}");
        b.set(
            "toString",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::string(text.clone()))
            })))),
        );
    }
    error
}

/// Build the event object an operation delivers.
fn event(target: &Value, ty: &str, extra: &[(&'static str, Value)]) -> Value {
    let event = Value::object();
    {
        let mut b = event.as_object().borrow_mut();
        b.set("type", Value::string(ty));
        b.set("target", target.clone());
        b.set("currentTarget", target.clone());
        b.set("bubbles", Value::Bool(false));
        b.set("cancelable", Value::Bool(false));
        b.set("defaultPrevented", Value::Bool(false));
        for (key, value) in extra {
            b.set(key, value.clone());
        }
    }
    event
}

/// Fire `ty` at `target` now: the `on<ty>` property first, then the listeners.
pub(crate) fn emit(
    it: &mut Interpreter,
    target: &Value,
    listeners: &Listeners,
    ty: &str,
    extra: &[(&'static str, Value)],
) -> swiftforge_js::Result<()> {
    let event = event(target, ty, extra);
    // `on<type>` is a property the page assigns, so it is read at fire time —
    // a handler set after the call still runs.
    let handler = match target {
        Value::Object(o) => o.borrow().get(&format!("on{ty}")).cloned(),
        _ => None,
    };
    if let Some(cb) = handler {
        if matches!(cb, Value::Function(_)) {
            it.invoke(target.clone(), cb, vec![event.clone()])?;
        }
    }
    let registered: Vec<Value> = listeners
        .borrow()
        .iter()
        .filter(|(registered, _)| registered == ty)
        .map(|(_, handler)| handler.clone())
        .collect();
    for cb in registered {
        it.invoke(target.clone(), cb, vec![event.clone()])?;
    }
    Ok(())
}

/// Fire `ty` at `request` in a later task.
///
/// `done` runs after the handlers, so a transaction can count its request as
/// finished once the page's callback has returned — and only then decide that it
/// is complete.
pub(crate) fn fire_later(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    ty: &'static str,
    extra: Vec<(&'static str, Value)>,
    done: Option<Rc<dyn Fn()>>,
) {
    let request = request.clone();
    let listeners = listeners.clone();
    let task = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
        if let Value::Object(o) = &request {
            o.borrow_mut().set("readyState", Value::string("done"));
        }
        emit(it, &request, &listeners, ty, &extra)?;
        if let Some(done) = &done {
            done();
        }
        Ok(Value::Undefined)
    }))));
    state.timers.borrow_mut().schedule(0.0, None, task);
}
