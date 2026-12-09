//! Regression: `let`/`const` for-loop init must be scoped to the loop.
//!
//! A C-style `for (let i = 0; ...; i++)` desugars to `init; while (test) { body; update; }`.
//! The init is a lexical declaration and must NOT leak into the enclosing
//! function, or it shadows an outer binding of the same name. The original bug:
//! `function f(i){ for(let i=0;i<3;i++){} i() }` left `i === 3` (the counter),
//! so `i()` threw "3 is not a function".

use swiftforge_js::{Context, Interpreter, Value};

struct C;
impl Context for C {
    fn get_global(&self, _n: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool {
        false
    }
    fn call_method(&self, _t: &Value, _m: &str, _a: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn run(src: &str) -> Value {
    let ctx = C;
    let mut it = Interpreter::new(&ctx);
    let p = swiftforge_js::parse(src).unwrap();
    it.run(&p).unwrap()
}

#[test]
fn let_for_init_does_not_shadow_param() {
    // `i` is a parameter holding a function; the loop's `let i` must not leak.
    let v = run(
        "function f(i){ for(let i=0;i<3;i++){} return i(); } f(function(){return 42;})",
    );
    assert_eq!(v.to_number(), 42.0, "let for-init leaked: {}", v.to_string());
}

#[test]
fn let_for_body_can_use_loop_var() {
    // The loop variable is visible in init/test/body/update.
    let v = run("let s=0; for(let i=0;i<5;i++){ s+=i; } s");
    assert_eq!(v.to_number(), 10.0);
}

#[test]
fn multi_declarator_let_for_init_does_not_shadow_param() {
    // `for (let i = 0, j = 0; ...)` is a `NoScopeBlock` of declarations; it is
    // still lexical, so it must not overwrite a parameter of the same name.
    let v = run(
        "function f(i){ for(let i=0,j=[1,2];i<j.length;i++){} return i; } f(7)",
    );
    assert_eq!(v.to_number(), 7.0, "multi-declarator let for-init leaked: {}", v.to_string());
}

#[test]
fn var_for_init_still_function_scoped() {
    // `var` is function-scoped, so it DOES leak (and shadows) — that's correct.
    let v = run("function f(){ for(var i=0;i<3;i++){} return i; } f()");
    assert_eq!(v.to_number(), 3.0);
}