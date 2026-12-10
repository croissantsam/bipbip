//! Cross-origin isolation: `crossOriginIsolated`, and the `SharedArrayBuffer`
//! that exists only when it holds.
//!
//! A document is cross-origin isolated when the response carried both
//! `Cross-Origin-Opener-Policy: same-origin` and
//! `Cross-Origin-Embedder-Policy: require-corp`
//! (`swiftforge_origin::isolation`). Only then may its scripts build a
//! `SharedArrayBuffer`; that is the browser rule, and it is a property of the
//! document, not a host setting.
//!
//! The JS crate installs `SharedArrayBuffer` with the other builtins, before any
//! document is known. A document that is **not** isolated gets `undefined` here,
//! which shadows the builtin: `typeof SharedArrayBuffer === "undefined"` is what
//! isolation-gated code tests, so an undefined global is the honest answer and a
//! throwing constructor would not be (it would pass a feature check and fail
//! later).
//!
//! Limit, stated: this gates the constructor, not the bytes. A view over a
//! buffer that another isolated document created still works, because the JS
//! crate shares the bytes and this module cannot see them.

use swiftforge_js::Interpreter;

use crate::context::WebContext;

impl WebContext {
    /// Install `crossOriginIsolated` (and withhold `SharedArrayBuffer` when the
    /// document is not isolated).
    pub(crate) fn install_isolation(
        &self,
        interp: &mut Interpreter,
        global: &swiftforge_js::runtime::Env,
        window: &swiftforge_js::Value,
    ) {
        self.apply_isolation(interp, global, window);
    }

    /// Adopt the document's isolation, after the headers are known.
    ///
    /// The navigation calls this before the document's scripts run, so a script
    /// never sees one value and then another.
    pub fn set_cross_origin_isolated(&self, interp: &mut Interpreter, isolated: bool) {
        self.state.cross_origin_isolated.set(isolated);
        let global = interp.global();
        let window = self.window_value();
        self.apply_isolation(interp, &global, &window);
    }

    /// Whether this document is cross-origin isolated.
    pub fn cross_origin_isolated(&self) -> bool {
        self.state.cross_origin_isolated.get()
    }

    fn apply_isolation(
        &self,
        _interp: &mut Interpreter,
        global: &swiftforge_js::runtime::Env,
        window: &swiftforge_js::Value,
    ) {
        let isolated = self.state.cross_origin_isolated.get();
        global.borrow_mut().define(
            "crossOriginIsolated".to_string(),
            swiftforge_js::Value::Bool(isolated),
        );
        if let swiftforge_js::Value::Object(window_object) = window {
            window_object
                .borrow_mut()
                .set("crossOriginIsolated", swiftforge_js::Value::Bool(isolated));
        }
        // The JS crate installs `SharedArrayBuffer` with the other builtins, so
        // keep the constructor: a document learns whether it is isolated only
        // after it exists, and the constructor has to come back when it is.
        let mut scope = global.borrow_mut();
        if self.state.shared_array_buffer.borrow().is_none() {
            if let Some(ctor) = scope.get("SharedArrayBuffer") {
                if matches!(ctor, swiftforge_js::Value::Function(_)) {
                    *self.state.shared_array_buffer.borrow_mut() = Some(ctor);
                }
            }
        }
        let saved = self.state.shared_array_buffer.borrow().clone();
        let bound = match (isolated, saved) {
            (true, Some(ctor)) => ctor,
            // No builtin to restore (a host that removed it): leave it absent
            // rather than invent one.
            _ => swiftforge_js::Value::Undefined,
        };
        scope.define("SharedArrayBuffer".to_string(), bound);
    }
}
