//! `window.history`, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the size limit
//! (`AGENTS.md` rule 6). The code is the same; only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::WebContext;

use super::fetch_policy::push_state;

impl WebContext {
    /// `window.history`: `pushState`/`replaceState` move the document's URL
    /// without loading a document; `back`/`forward`/`go` are inert because the
    /// embedder owns session history.
    pub(crate) fn install_history(&self, global: &swiftforge_js::runtime::Env, window: &Value) {
        // window.history
        //
        // `pushState`/`replaceState` are what client-side routers live on: they
        // move the document's URL — and with it `location` reads and every
        // relative resolution — without loading a document, and carry an opaque
        // state. They stay inside the document's origin: a page must not be able
        // to dress itself up as another site.
        let history = Value::object();
        let state = self.state.clone();
        let target = history.clone();
        history.as_object().borrow_mut().set(
            "pushState",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                push_state(&state, &target, &args, false)
            })))),
        );
        let state = self.state.clone();
        let target = history.clone();
        history.as_object().borrow_mut().set(
            "replaceState",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                push_state(&state, &target, &args, true)
            })))),
        );
        // `back`/`forward`/`go` walk session history, which the embedder owns:
        // they stay inert here rather than pretending to move.
        for method in ["back", "forward", "go"] {
            history.as_object().borrow_mut().set(
                method,
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
        }
        history
            .as_object()
            .borrow_mut()
            .set("length", Value::Number(1.0));
        history.as_object().borrow_mut().set("state", Value::Null);
        *self.state.history_obj.borrow_mut() = Some(history.clone());
        window
            .as_object()
            .borrow_mut()
            .set("history", history.clone());
        // Bundles address `history` bare (`history.replaceState = …`), so the
        // object has to be a global binding as well as a `window` property.
        global.borrow_mut().define("history".to_string(), history);
    }
}
