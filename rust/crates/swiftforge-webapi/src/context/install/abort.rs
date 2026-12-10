//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the 1000-line
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;
use crate::context::events::values_match;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_abort(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env) {
        // AbortController / AbortSignal: used by fetch and router code to cancel
        // work. Self-contained (no DOM node machinery): listeners are stored in a
        // hidden `__l` array and invoked through the interpreter on abort().
        let make_signal = || {
            let sig = Value::object();
            {
                let o = sig.as_object();
                let mut b = o.borrow_mut();
                b.set("aborted", Value::Bool(false));
                b.set("reason", Value::Undefined);
                b.set("onabort", Value::Undefined);
                b.set("__l", Value::array(vec![]));
            }
            let sig_add = sig.clone();
            sig.as_object().borrow_mut().set(
                "addEventListener",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    if ty == "abort" && matches!(cb, Value::Function(_)) {
                        sig_add
                            .as_object()
                            .borrow()
                            .get("__l")
                            .unwrap()
                            .as_object()
                            .borrow_mut()
                            .elements
                            .push(cb);
                    }
                    Ok(Value::Undefined)
                })))),
            );
            let sig_rm = sig.clone();
            sig.as_object().borrow_mut().set(
                "removeEventListener",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    if ty == "abort" {
                        if let Some(Value::Object(l)) =
                            sig_rm.as_object().borrow().get("__l").cloned()
                        {
                            let mut b = l.borrow_mut();
                            b.elements.retain(|h| !values_match(h, &cb));
                        }
                    }
                    Ok(Value::Undefined)
                })))),
            );
            let sig_tif = sig.clone();
            sig.as_object().borrow_mut().set(
                "throwIfAborted",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                    let b = sig_tif.as_object().borrow();
                    if matches!(b.get("aborted"), Some(Value::Bool(true))) {
                        let reason = b.get("reason").cloned().unwrap_or(Value::Undefined);
                        drop(b);
                        return Err(swiftforge_js::Error::new(reason.to_string()));
                    }
                    Ok(Value::Undefined)
                })))),
            );
            sig
        };
        let abort_ctor = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
            let sig = make_signal();
            let ctrl = Value::object();
            ctrl.as_object().borrow_mut().set("signal", sig.clone());
            ctrl.as_object().borrow_mut().set(
                "abort",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
                    // Already aborted? no-op.
                    let already = matches!(
                        sig.as_object().borrow().get("aborted"),
                        Some(Value::Bool(true))
                    );
                    if already {
                        return Ok(Value::Undefined);
                    }
                    let reason = args.first().cloned().unwrap_or_else(|| {
                        Value::string("AbortError: signal is aborted without reason")
                    });
                    {
                        let mut b = sig.as_object().borrow_mut();
                        b.set("aborted", Value::Bool(true));
                        b.set("reason", reason.clone());
                    }
                    // Build a minimal abort event and dispatch to listeners + onabort.
                    let ev = Value::object();
                    ev.as_object()
                        .borrow_mut()
                        .set("type", Value::string("abort"));
                    ev.as_object().borrow_mut().set("target", sig.clone());
                    let listeners = match sig.as_object().borrow().get("__l").cloned() {
                        Some(Value::Object(l)) => l.borrow().elements.clone(),
                        _ => vec![],
                    };
                    for cb in listeners {
                        let _ = it.invoke(sig.clone(), cb, vec![ev.clone()]);
                    }
                    if let Some(Value::Function(onabort)) =
                        sig.as_object().borrow().get("onabort").cloned()
                    {
                        let _ = it.invoke(sig.clone(), Value::Function(onabort), vec![ev.clone()]);
                    }
                    Ok(Value::Undefined)
                })))),
            );
            Ok(ctrl)
        }))));
        global
            .borrow_mut()
            .define("AbortController".to_string(), abort_ctor);

    }
}
