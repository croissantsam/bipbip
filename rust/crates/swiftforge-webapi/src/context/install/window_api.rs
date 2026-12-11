//! `window` and its `location`, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the size
//! limit (`AGENTS.md` rule 6) and every function readable. The code is the
//! same; only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::{
    install_window_event_handlers, mark_location, NavigationRequest, WebContext,
};

impl WebContext {
    /// The `window` object and its `location`, with the values a page reads
    /// before the document URL is known. Answers the window it built.
    pub(crate) fn install_window(&self) -> Value {
        // window
        let window = Value::object();
        window
            .as_object()
            .borrow_mut()
            .set("__isWindow", Value::Bool(true));
        let win_loc = Value::object();
        win_loc
            .as_object()
            .borrow_mut()
            .set("hash", Value::string(""));
        win_loc
            .as_object()
            .borrow_mut()
            .set("href", Value::string(""));
        win_loc
            .as_object()
            .borrow_mut()
            .set("pathname", Value::string("/"));
        win_loc
            .as_object()
            .borrow_mut()
            .set("search", Value::string(""));
        // Present from the start, as in a browser, so code that reads them
        // before the URL is known does not see `undefined`.
        for (k, v) in [
            ("protocol", ""),
            ("host", ""),
            ("hostname", ""),
            ("port", ""),
            ("origin", "null"),
        ] {
            win_loc
                .as_object()
                .borrow_mut()
                .set(k, Value::string(v));
        }
        // `location.assign`/`replace`/`reload`: the document asks to navigate,
        // and the embedder (the browser's frame loader) loads the new document.
        // `location.href = …` goes through `set_prop`, which recognises this very
        // object and records the same request.
        for method in ["assign", "replace"] {
            let state = self.state.clone();
            win_loc.as_object().borrow_mut().set(
                method,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    if let Some(url) = args.first() {
                        *state.pending_navigation.borrow_mut() =
                            Some(NavigationRequest::get(url.to_string()));
                    }
                    Ok(Value::Undefined)
                })))),
            );
        }
        let state = self.state.clone();
        win_loc.as_object().borrow_mut().set(
            "reload",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let current = state.page_url.borrow().clone();
                *state.pending_navigation.borrow_mut() = Some(NavigationRequest::get(current));
                Ok(Value::Undefined)
            })))),
        );
        mark_location(&win_loc, &window);
        *self.state.location_obj.borrow_mut() = Some(win_loc.clone());
        window.as_object().borrow_mut().set("location", win_loc);
        // Handler attributes exist before the page assigns them; feature
        // detection (`'onhashchange' in window`) depends on it.
        install_window_event_handlers(&window);
        window
            .as_object()
            .borrow_mut()
            .set("defaultView", window.clone());
        window
            .as_object()
            .borrow_mut()
            .set("screenX", Value::Number(0.0));
        window
            .as_object()
            .borrow_mut()
            .set("screenY", Value::Number(0.0));
        window
    }

    /// `self`, `top` and `parent`, all this window: a page has no other window
    /// to name.
    pub(crate) fn install_window_aliases(
        &self,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        // Common browser globals used by framework bundles.
        global
            .borrow_mut()
            .define("self".to_string(), window.clone());
        global
            .borrow_mut()
            .define("top".to_string(), window.clone());
        global
            .borrow_mut()
            .define("parent".to_string(), window.clone());
    }
}
