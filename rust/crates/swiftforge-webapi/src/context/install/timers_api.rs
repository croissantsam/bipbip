//! The timers and the small globals around them, installed by
//! `WebContext::install_globals`. Split out of `context/install.rs` to keep
//! every file under the size limit (`AGENTS.md` rule 6). The code is the same;
//! only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::WebContext;

impl WebContext {
    /// `setTimeout`/`setInterval`/`clearTimeout`/`clearInterval` and
    /// `queueMicrotask`, on the document's controllable clock.
    pub(crate) fn install_timers(&self, global: &swiftforge_js::runtime::Env) {
        // setTimeout / setInterval / clearTimeout / clearInterval / queueMicrotask
        let state = self.state.clone();
        global.borrow_mut().define(
            "setTimeout".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let id = state.timers.borrow_mut().schedule(delay, None, cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "setInterval".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let id = state
                    .timers
                    .borrow_mut()
                    .schedule(delay, Some(delay.max(1.0)), cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "clearTimeout".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                state.timers.borrow_mut().clear(id);
                Ok(Value::Undefined)
            })))),
        );
        let clear_timeout = global
            .borrow()
            .get("clearTimeout")
            .clone()
            .unwrap_or(Value::Undefined);
        global
            .borrow_mut()
            .define("clearInterval".to_string(), clear_timeout);
        // queueMicrotask: schedule a 0 timer.
        let state = self.state.clone();
        global.borrow_mut().define(
            "queueMicrotask".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                state.timers.borrow_mut().schedule(0.0, None, cb);
                Ok(Value::Undefined)
            })))),
        );
    }

    /// `alert` and `structuredClone`: the two small globals a bundle calls
    /// before its first render.
    pub(crate) fn install_misc_globals(&self, global: &swiftforge_js::runtime::Env) {
        global.borrow_mut().define(
            "alert".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        global.borrow_mut().define(
            "structuredClone".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(a.first().cloned().unwrap_or(Value::Undefined))
            })))),
        );
        // Proxy comes from the JS crate
        // (`runtime/builtins/proxy.rs::install_proxy`), with real traps;
        // defining a passthrough here would shadow it.
        // Reflect is installed by the JS crate
        // (`runtime/builtins/object.rs::install_reflect`); defining a bare
        // object here would shadow the real one.
    }

    /// `reportError`: React routes recoverable hydration errors through it.
    /// Without it those errors vanish and the only trace left is the generic
    /// "error #423" fallback.
    pub(crate) fn install_report_error(
        &self,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let state = self.state.clone();
        let report_error =
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let v = args.first().cloned().unwrap_or(Value::Undefined);
                let desc = match &v {
                    Value::Object(o) => {
                        let b = o.borrow();
                        let name = b.get("name").map(|x| x.to_string()).unwrap_or_default();
                        let msg = b.get("message").map(|x| x.to_string()).unwrap_or_default();
                        let stack = b.get("stack").map(|x| x.to_string()).unwrap_or_default();
                        drop(b);
                        if stack.is_empty() {
                            format!("{name}: {msg}")
                        } else {
                            format!("{name}: {msg}\n{stack}")
                        }
                    }
                    other => other.to_string(),
                };
                state
                    .console
                    .borrow_mut()
                    .push(format!("[reportError] {desc}"));
                Ok(Value::Undefined)
            }))));
        global
            .borrow_mut()
            .define("reportError".to_string(), report_error.clone());
        window
            .as_object()
            .borrow_mut()
            .set("reportError", report_error);
    }

    /// `getComputedStyle`: the host's painted box is the geometry.
    pub(crate) fn install_computed_style(&self, global: &swiftforge_js::runtime::Env) {
        let state = self.state.clone();
        global.borrow_mut().define(
            "getComputedStyle".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let element = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(crate::dom::computed_style(&state, &element))
            })))),
        );
    }
}
