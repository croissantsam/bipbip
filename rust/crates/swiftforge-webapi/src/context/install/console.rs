//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the 1000-line
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;
use super::super::console_arg;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_console(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env) {
        // console
        let console = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
        let state = self.state.clone();
        // log/error/warn/info/debug all capture into the ring buffer, prefixed
        // with their level. Capturing error/warn is essential for diagnosing
        // framework code (e.g. React reports caught render errors via
        // console.error) without patching the bundle and shifting offsets.
        for m in ["log", "error", "warn", "info", "debug"] {
            let state = state.clone();
            console.as_object().borrow_mut().set(
                m,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let parts: Vec<String> = args.iter().map(console_arg).collect();
                    let prefix = if m == "log" {
                        String::new()
                    } else {
                        format!("[{m}] ")
                    };
                    state
                        .console
                        .borrow_mut()
                        .push(format!("{prefix}{}", parts.join(" ")));
                    Ok(Value::Undefined)
                })))),
            );
        }
        // `console.assert(cond, ...)`: pages carry these as debug checks and a
        // missing method is a crash, not a silent no-op. A falsy condition
        // records the failure in the same ring buffer as `console.error`.
        let assert_state = self.state.clone();
        console.as_object().borrow_mut().set(
            "assert",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if args.first().map(|v| !v.is_truthy()).unwrap_or(true) {
                    let mut parts = vec!["Assertion failed".to_string()];
                    parts.extend(args.iter().skip(1).map(console_arg));
                    assert_state
                        .console
                        .borrow_mut()
                        .push(format!("[assert] {}", parts.join(" ")));
                }
                Ok(Value::Undefined)
            })))),
        );
        global.borrow_mut().define("console".to_string(), console);

    }
}
