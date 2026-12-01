//! Regression tests for getters/setters and let/const block scoping.
//!
//! These back the streaming-hydration fixes: class/object `get x(){}` accessors
//! (TanStack Router uses `get fullPath()`), and `let`/`const` NOT being hoisted
//! like `var` (a block-scoped `let g` must not shadow a function-scope `g`).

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
}

fn run(src: &str) -> String {
    let mut it = Interpreter::new(&Ctx);
    let p = swiftforge_js::parse(src).expect("parse");
    it.run(&p).expect("run").to_string()
}

#[test]
fn class_getter() {
    assert_eq!(run("class A{get x(){return 42}}; new A().x"), "42");
}

#[test]
fn class_getter_uses_this() {
    assert_eq!(
        run("class A{constructor(){this._v=7} get v(){return this._v}}; new A().v"),
        "7"
    );
}

#[test]
fn object_getter() {
    assert_eq!(run("var o={get y(){return 7}}; o.y"), "7");
}

#[test]
fn let_does_not_hoist_over_function_scope() {
    // A block-scoped `let g` must not shadow the function-scope `g` outside the
    // block. Before the fix, hoisting `let g` made `g` undefined at the call.
    let src = r#"
        function g(){ return "outer" }
        function h(){
            var r = g();
            { let g = 1; r = r + g; }
            return r + g();
        }
        h()
    "#;
    assert_eq!(run(src), "outer1outer");
}

#[test]
fn let_shadows_within_block() {
    let src = r#"
        var x = 1;
        { let x = 2; }
        x
    "#;
    assert_eq!(run(src), "1");
}

#[test]
fn var_hoists_from_nested_block() {
    // `var` is function-scoped: visible before its declaration (as undefined).
    let src = r#"
        function f(){
            var a = typeof v;
            { var v = 5; }
            return a + ":" + v;
        }
        f()
    "#;
    assert_eq!(run(src), "undefined:5");
}