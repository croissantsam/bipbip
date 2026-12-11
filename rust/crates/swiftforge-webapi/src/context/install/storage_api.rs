//! Storage, `matchMedia`, the scroll stubs and `CSSStyleSheet`, installed by
//! `WebContext::install_globals`. Split out of `context/install.rs` to keep
//! every file under the size limit (`AGENTS.md` rule 6). The code is the same;
//! only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::{make_storage, StorageKind, WebContext};

use super::media_query_matches;

impl WebContext {
    /// `localStorage` and `sessionStorage`, on `window` and as globals.
    pub(crate) fn install_storage(
        &self,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        for (storage_name, kind) in [
            ("localStorage", StorageKind::Local),
            ("sessionStorage", StorageKind::Session),
        ] {
            let s = make_storage(self.state.clone(), kind);
            window.as_object().borrow_mut().set(storage_name, s.clone());
            global.borrow_mut().define(storage_name.to_string(), s);
        }
    }

    /// `matchMedia`: answers from the viewport this document was laid out for
    /// and the host's colour-scheme preference.
    pub(crate) fn install_match_media(
        &self,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let media_state = self.state.clone();
        let match_media = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let query = args.first().map(|v| v.to_string()).unwrap_or_default();
            let matches = media_query_matches(&media_state, &query);
            let mql = Value::object();
            if let Value::Object(o) = &mql {
                let mut m = o.borrow_mut();
                m.set("matches", Value::Bool(matches));
                m.set("media", Value::string(query));
                m.set("onchange", Value::Null);
                let noop = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                }))));
                m.set("addEventListener", noop.clone());
                m.set("removeEventListener", noop.clone());
                m.set("addListener", noop.clone());
                m.set("removeListener", noop);
                m.set(
                    "dispatchEvent",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Bool(true))
                    })))),
                );
            }
            Ok(mql)
        }))));
        window
            .as_object()
            .borrow_mut()
            .set("matchMedia", match_media.clone());
        global
            .borrow_mut()
            .define("matchMedia".to_string(), match_media);
    }

    /// `scrollTo`/`scrollBy`/`scroll` and the scroll offsets. The page's layout
    /// has no scroll position of its own, so these answer nothing, but a page
    /// calls them outright and a missing one is a crash.
    pub(crate) fn install_scroll_stubs(
        &self,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let noop_scroll = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        }))));
        for scroll_fn in ["scrollTo", "scrollBy", "scroll"] {
            window
                .as_object()
                .borrow_mut()
                .set(scroll_fn, noop_scroll.clone());
            global
                .borrow_mut()
                .define(scroll_fn.to_string(), noop_scroll.clone());
        }
        for scroll_prop in ["scrollX", "scrollY", "pageXOffset", "pageYOffset"] {
            window
                .as_object()
                .borrow_mut()
                .set(scroll_prop, Value::Number(0.0));
        }
    }

    /// `CSSStyleSheet` and its two adoptable-sheet methods, which bundles call
    /// during feature detection.
    pub(crate) fn install_css_sheet(&self, global: &swiftforge_js::runtime::Env) {
        // WeakMap and WeakSet are real collections from the JS crate
        // (`runtime/builtins/sets.rs`), installed with the other builtins.
        let sheet = Value::object();
        if let Value::Object(o) = &sheet {
            o.borrow_mut().set(
                "replaceSync",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
            o.borrow_mut().set(
                "insertRule",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Number(0.0))
                })))),
            );
        }
        global.borrow_mut().define(
            "CSSStyleSheet".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(sheet.clone())
            })))),
        );
    }
}
