//! M9: inline-cache correctness and profiling counters.
//!
//! The monomorphic property-access cache must return correct values even after
//! the cached object is mutated (write barrier invalidates), and the profiler
//! must count evals/calls/gets/sets and IC hits/misses.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Object, Value};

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

fn run(src: &str) -> (Value, swiftforge_js::Profile) {
    let ctx = C;
    let mut it = Interpreter::new(&ctx);
    let p = swiftforge_js::parse(src).unwrap();
    let v = it.run(&p).unwrap();
    (v, it.profile().clone())
}

#[test]
fn ic_returns_fresh_value_after_mutation() {
    // Repeated reads of o.x populate the IC; then mutate and read again.
    let (v, prof) = run(
        "let o = {x: 1}; let a = o.x; let b = o.x; o.x = 99; o.x",
    );
    assert_eq!(v.to_number(), 99.0);
    // We should have at least one IC hit from the repeated reads.
    assert!(prof.ic_hits > 0, "expected IC hits, got {}", prof.report());
}

#[test]
fn ic_miss_then_hit() {
    let (_v, prof) = run("let o = {a: 1}; o.a; o.a; o.a");
    assert!(prof.ic_hits >= 2, "report: {}", prof.report());
}

#[test]
fn profiler_counts_work() {
    let (_v, prof) = run("function f(x){ return x + 1; } let y = f(2); y");
    assert!(prof.calls >= 1, "calls: {}", prof.calls);
    assert!(prof.evals > 0, "evals: {}", prof.evals);
}

#[test]
fn ic_does_not_break_missing_props() {
    let (v, _p) = run("let o = {}; o.missing");
    assert_eq!(v.to_string(), "undefined");
}

#[test]
fn object_identity_still_works() {
    // Sanity: the Rc<Object> model is intact (used by the IC keying).
    let o = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
    assert!(matches!(o, Value::Object(_)));
}