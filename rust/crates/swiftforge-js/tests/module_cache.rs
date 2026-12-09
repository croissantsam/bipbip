//! The ES-module cache belongs to one interpreter, not to the thread: evaluating
//! the same module URL in a second document must run the module again, in that
//! document's globals. A thread-wide cache made the second page reuse the
//! first page's module scopes — and with them its `window`, so timers and
//! `requestAnimationFrame` scheduled by framework code went to a page that was
//! no longer running (Speedometer's harness saw every await "give up").

use std::cell::Cell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Value};

struct CountingCtx {
    calls: Rc<Cell<u32>>,
}

impl Context for CountingCtx {
    fn get_global(&self, name: &str) -> Option<Value> {
        if name != "bump" {
            return None;
        }
        let calls = self.calls.clone();
        Some(Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
            move |_i, _t, _a| {
                calls.set(calls.get() + 1);
                Ok(Value::Undefined)
            },
        )))))
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

#[test]
fn two_interpreters_evaluate_the_same_module_url_in_their_own_globals() {
    let calls = Rc::new(Cell::new(0));
    let ctx = CountingCtx {
        calls: calls.clone(),
    };
    let source = "bump(); export const answer = 42;";

    let mut first = Interpreter::new(&ctx);
    first
        .eval_module_cached_url(source, "https://example.test/app.mjs")
        .expect("first evaluation");
    assert_eq!(calls.get(), 1);

    // A second document on the same thread: its own cache, so the module runs
    // again instead of returning the first interpreter's namespace.
    let mut second = Interpreter::new(&ctx);
    second
        .eval_module_cached_url(source, "https://example.test/app.mjs")
        .expect("second evaluation");
    assert_eq!(calls.get(), 2, "the second interpreter reused the first one's module");

    // Within one interpreter the module still runs once.
    first
        .eval_module_cached_url(source, "https://example.test/app.mjs")
        .expect("cached evaluation");
    assert_eq!(calls.get(), 2, "a module must not be re-evaluated in its own document");
}
