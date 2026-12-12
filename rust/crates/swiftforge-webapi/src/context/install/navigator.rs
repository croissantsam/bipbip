//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the size
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;
use super::super::resolve_against;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_navigator(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env, window: &Value) {
        // navigator
        let navigator = Value::object();
        navigator
            .as_object()
            .borrow_mut()
            .set(
                "userAgent",
                // The UA a browser-like engine presents. Libraries parse it to
                // decide which features exist (core-js, for one, reads the
                // Chrome version before trusting the native Promise); a made-up
                // name makes every such check take the oldest path.
                Value::string(
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
                     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                ),
            );
        navigator
            .as_object()
            .borrow_mut()
            .set("appVersion", Value::string("4.0"));
        navigator
            .as_object()
            .borrow_mut()
            .set("language", Value::string("en-US"));
        navigator.as_object().borrow_mut().set(
            "languages",
            Value::array(vec![Value::string("en-US"), Value::string("en")]),
        );
        navigator
            .as_object()
            .borrow_mut()
            .set("platform", Value::string("macOS"));
        navigator
            .as_object()
            .borrow_mut()
            .set("vendor", Value::string(""));
        navigator
            .as_object()
            .borrow_mut()
            .set("hardwareConcurrency", Value::Number(1.0));
        navigator
            .as_object()
            .borrow_mut()
            .set("maxTouchPoints", Value::Number(0.0));
        navigator
            .as_object()
            .borrow_mut()
            .set("onLine", Value::Bool(true));
        navigator
            .as_object()
            .borrow_mut()
            .set("clipboard", Value::object());
        navigator.as_object().borrow_mut().set(
            "sendBeacon",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Bool(true)),
            )))),
        );
        navigator
            .as_object()
            .borrow_mut()
            .set("userAgentData", Value::object());
        // Geolocation, `navigator.clipboard`, `navigator.permissions` and
        // `Notification` attach to this same navigator. They are the device
        // crate's (ADR 0071); each one asks the host through that crate's
        // `Host` trait, and none of them reaches a device itself.
        swiftforge_device::install(interp, &self.state, &navigator);
        // `navigator.mediaDevices.getDisplayMedia`, behind the display-capture
        // prompt and backed by the host's screen (ADR 0080).
        crate::display_capture::install(&self.state, &navigator);
        // `navigator.requestMediaKeySystemAccess`: the ClearKey key system
        // (ADR 0079).
        swiftforge_eme::install(&navigator);
        // Storage and background work: the global `caches` (also a `window`
        // property) and `navigator.serviceWorker` / `navigator.storage`, all
        // bound to the origin crate's back ends.
        let cache_host: Rc<dyn swiftforge_cache_storage::Host> = self.state.clone();
        let caches = swiftforge_cache_storage::install(&window, &cache_host);
        global.borrow_mut().define("caches".to_string(), caches);
        crate::service_worker::install(interp, &self.state, &navigator);
        let opfs_host: Rc<dyn swiftforge_opfs::Host> = self.state.clone();
        swiftforge_opfs::install(&navigator, &opfs_host);
        // `navigator.gpu` and the usage constants a page reads as globals.
        crate::webgpu::install(&navigator, global);
        global
            .borrow_mut()
            .define("navigator".to_string(), navigator);

    }
}
