//! Repro for logical-assignment persistence (||=, &&=, ??=).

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
fn logical_assign_or_persists() {
    // var x; (x ||= 5); x  => 5
    let v = run("var x; (x ||= 5); x");
    assert_eq!(v.to_number(), 5.0, "||= did not persist: {}", v.to_string());
}

#[test]
fn logical_assign_or_skips_when_truthy() {
    let v = run("var x = 9; (x ||= 5); x");
    assert_eq!(v.to_number(), 9.0);
}

#[test]
fn logical_assign_and_persists() {
    let v = run("var x = 1; (x &&= 7); x");
    assert_eq!(v.to_number(), 7.0, "&&= did not persist: {}", v.to_string());
}

#[test]
fn logical_assign_coalesce_persists() {
    let v = run("var x; (x ??= 3); x");
    assert_eq!(v.to_number(), 3.0, "??= did not persist: {}", v.to_string());
}

#[test]
fn logical_assign_in_comma_expr() {
    // Mirrors: return Gc ||= Wc(), jsx(aa, {promise: Gc})
    let v = run(
        "var Gc; var calls = 0; function Wc(){ calls++; return 42; } \
         function Kc(){ return (Gc ||= Wc()), Gc; } var r1 = Kc(); var r2 = Kc(); [r1, r2, calls]",
    );
    let a = v.as_object();
    let _ = a.borrow().get("__array").is_some();
    // array-like: check via to_string
    let s = v.to_string();
    assert!(s.contains("42"), "result was {s}");
    // calls should be 1 (Wc only invoked once): "42,42,1"
    assert!(s.ends_with(",1") || s.ends_with(", 1"), "Wc called more than once: {s}");
}

#[test]
fn comma_return_object_literal() {
    // Exact shape: return (Gc ||= Wc()), {promise: Gc}
    let v = run(
        "var Gc; var calls = 0; function Wc(){ calls++; return 42; } \
         function Kc(){ return (Gc ||= Wc()), {promise: Gc}; } \
         var r1 = Kc(); var r2 = Kc(); [r1.promise, r2.promise, calls]",
    );
    let s = v.to_string();
    assert!(s.contains("42"), "promise not 42: {s}");
    assert!(s.ends_with(",1") || s.ends_with(", 1"), "Wc called more than once: {s}");
}

#[test]
fn comma_return_no_parens() {
    // Without parens around the assignment: return Gc ||= Wc(), {promise: Gc}
    let v = run(
        "var Gc; var calls = 0; function Wc(){ calls++; return 42; } \
         function Kc(){ return Gc ||= Wc(), {promise: Gc}; } \
         var r1 = Kc(); var r2 = Kc(); [r1.promise, r2.promise, calls]",
    );
    let s = v.to_string();
    assert!(s.contains("42"), "promise not 42: {s}");
    assert!(s.ends_with(",1") || s.ends_with(", 1"), "Wc called more than once: {s}");
}