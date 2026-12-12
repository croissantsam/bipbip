//! `window` as an `EventTarget` and the timer hooks it carries, installed by
//! `WebContext::install_globals`. Split out of `context/install.rs` to keep
//! every file under the size limit (`AGENTS.md` rule 6). The code is the same;
//! only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Interpreter, Value};

use crate::context::{values_match, WebContext, WebState};

impl WebContext {
    /// `window` as an `EventTarget`: its own handler list, the same one the
    /// page fires `DOMContentLoaded`/`load` through.
    pub(crate) fn install_window_events(&self, window: &Value) {
        // window.addEventListener
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "addEventListener",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    state.window_handlers.borrow_mut().push((ty, cb));
                    Ok(Value::Undefined)
                },
            )))),
        );
        // Window is an EventTarget for document-level events (DOMContentLoaded,
        // load): removals are real, and `dispatchEvent` reaches the same list the
        // page fires, so both halves are observable from a script.
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "removeEventListener",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    state
                        .window_handlers
                        .borrow_mut()
                        .retain(|(t, h)| !(t == &ty && values_match(h, &cb)));
                    Ok(Value::Undefined)
                },
            )))),
        );
        let state = self.state.clone();
        let window_for_dispatch = window.clone();
        window.as_object().borrow_mut().set(
            "dispatchEvent",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |it, _t, args| {
                    let ev = args.first().cloned().unwrap_or(Value::Undefined);
                    dispatch_on_window(it, &state, &window_for_dispatch, &ev)
                },
            )))),
        );
    }

    /// The timer hooks a page reads off `window` before it falls back to the
    /// globals: a real `requestAnimationFrame`, and the two it probes for.
    pub(crate) fn install_window_timers(&self, window: &Value) {
        // requestAnimationFrame / cancelAnimationFrame on window too.
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "requestAnimationFrame",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let id = state.timers.borrow_mut().schedule_raf(cb);
                    Ok(Value::Number(id as f64))
                },
            )))),
        );
        window.as_object().borrow_mut().set(
            "cancelAnimationFrame",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        window.as_object().borrow_mut().set(
            "setTimeout",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
    }
}

/// Fire a window-targeted event on the window's own handler list.
///
/// The window is a one-node target: it is both the target and the current
/// target, at phase 2 (AT_TARGET), and its composed path is itself. It keeps
/// its own simple handler list (the page fires `DOMContentLoaded`/`load` from
/// it), so `once`/`passive` are not honoured here.
fn dispatch_on_window(
    it: &mut dyn swiftforge_js::NativeHost,
    state: &Rc<WebState>,
    window: &Value,
    ev: &Value,
) -> swiftforge_js::Result<Value> {
    let ty = match ev {
        Value::Object(o) => o
            .borrow()
            .get("type")
            .map(|v| v.to_string())
            .unwrap_or_default(),
        v => v.to_string(),
    };
    if let Value::Object(o) = ev {
        let mut b = o.borrow_mut();
        b.set("target", window.clone());
        b.set("currentTarget", window.clone());
        b.set("eventPhase", Value::Number(2.0));
        b.set("__path", Value::array(vec![window.clone()]));
    }
    let handlers: Vec<Value> = state
        .window_handlers
        .borrow()
        .iter()
        .filter(|(t, _)| t == &ty)
        .map(|(_, cb)| cb.clone())
        .collect();
    for h in handlers {
        it.invoke(window.clone(), h, vec![ev.clone()])?;
    }
    if let Value::Object(o) = ev {
        let mut b = o.borrow_mut();
        b.set("eventPhase", Value::Number(0.0));
        b.set("currentTarget", Value::Null);
        b.set("__path", Value::array(Vec::new()));
    }
    // `dispatchEvent` answers the inverse of `defaultPrevented`.
    let prevented = match ev {
        Value::Object(o) => o
            .borrow()
            .get("defaultPrevented")
            .map(|v| v.is_truthy())
            .unwrap_or(false),
        _ => false,
    };
    Ok(Value::Bool(!prevented))
}
