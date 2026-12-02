//! The call guard must turn unbounded recursion into a RangeError, not a crash.

use swiftforge_js::{Context, Interpreter, Value};

struct NoHost;

impl Context for NoHost {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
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

fn eval(src: &str) -> swiftforge_js::Result<Value> {
    let ctx = NoHost;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog)
}

#[test]
fn unbounded_recursion_errors_instead_of_overflowing() {
    // This used to abort the process with a stack overflow in debug builds: the
    // depth counter alone did not account for native stack use.
    let err = eval("function f(){ return f(); } f();").expect_err("must not succeed");
    assert!(
        err.message.contains("call stack"),
        "unexpected error: {}",
        err.message
    );
}

#[test]
fn mutual_recursion_is_bounded_too() {
    let err = eval("function a(){ return b(); } function b(){ return a(); } a();")
        .expect_err("must not succeed");
    assert!(err.message.contains("call stack"), "unexpected error: {}", err.message);
}

#[test]
fn ordinary_recursion_still_works() {
    assert_eq!(
        eval("function sum(n){ if (n === 0) return 0; return n + sum(n - 1); } sum(50)")
            .expect("recursion works")
            .to_number(),
        1275.0
    );
}
