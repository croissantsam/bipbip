//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the 1000-line
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_range(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env, window: &Value) {
        // `Range`/`Selection` are `swiftforge-selection` (ADR 0051): ranges read
        // the DOM the page already has (no layout, no rects), and the Selection
        // is built on first use and kept by the host, so
        // `document.getSelection()` and `window.getSelection()` return the same
        // object, as a browser does.
        let selection_host: Rc<dyn swiftforge_selection::Host> = self.state.clone();
        window.as_object().borrow_mut().set(
            "getSelection",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(swiftforge_selection::current_selection(&selection_host, 0))
            })))),
        );
        *self.state.window.borrow_mut() = Some(window.clone());
        global
            .borrow_mut()
            .define("window".to_string(), window.clone());

    }
}
