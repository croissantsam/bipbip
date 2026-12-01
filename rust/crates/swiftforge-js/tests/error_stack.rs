//! Error objects expose a V8-style `stack` string.
//!
//! React's error formatter reads `error.stack.trim()`; without a `stack`
//! property that threw "undefined is not a function" inside React's
//! error-reporting path (masking the real error).

use swiftforge_js::{Context, Interpreter, Value};

struct Ctx;
impl Context for Ctx {
    fn get_global(&self, _n: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _t: &Value,
        _m: &str,
        _a: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
    fn get_module_source(&self, _s: &str) -> Option<String> {
        None
    }
}

fn eval(src: &str) -> Result<Value, String> {
    let ctx = Ctx;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).map_err(|e| e.to_string())?;
    interp.run(&prog).map_err(|e| e.to_string())
}

#[test]
fn error_has_stack_string() {
    let v = eval("var e = new Error('boom'); typeof e.stack").unwrap();
    assert_eq!(v.to_string(), "string");
}

#[test]
fn error_stack_can_be_trimmed() {
    // The exact React formatter pattern: `error.stack.trim()`.
    let v = eval("var e = new TypeError('bad'); e.stack.trim().length > 0").unwrap();
    assert!(v.is_truthy());
}

#[test]
fn error_stack_includes_name_and_message() {
    let v = eval("var e = new RangeError('oops'); e.stack").unwrap();
    let s = v.to_string();
    assert!(s.contains("RangeError"), "stack missing name: {s}");
    assert!(s.contains("oops"), "stack missing message: {s}");
}