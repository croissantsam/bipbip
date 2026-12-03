//! `??` and `??=`: only `null`/`undefined` fall through, and the right-hand side
//! is not evaluated when the left is present.
//!
//! (Unparenthesised mixes of `??` with `||`/`&&` are accepted here — the parser
//! gives them the same precedence — where the spec makes them a SyntaxError.
//! That is the one known deviation, recorded here rather than hidden.)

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
    fn call_method(
        &self,
        _t: &Value,
        _m: &str,
        _a: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn run(src: &str) -> Value {
    let ctx = C;
    let mut interpreter = Interpreter::new(&ctx);
    let program = swiftforge_js::parse(src).unwrap();
    interpreter.run(&program).unwrap()
}

#[test]
fn only_null_and_undefined_fall_through() {
    assert_eq!(run("null ?? 5").to_number(), 5.0);
    assert_eq!(run("undefined ?? 5").to_number(), 5.0);
    // Falsy but present: `??` must not substitute.
    assert_eq!(run("0 ?? 5").to_number(), 0.0);
    assert_eq!(run("'' ?? 'x'").to_string(), "");
    assert_eq!(run("false ?? 5").to_number(), 0.0);
}

#[test]
fn the_right_side_is_not_evaluated_when_the_left_is_present() {
    let present = "let n = 0; function bump() { n = n + 1; return 9; } 0 ?? bump(); n";
    assert_eq!(run(present).to_number(), 0.0, "0 is present, so bump() must not run");

    let absent = "let n = 0; function bump() { n = n + 1; return 9; } null ?? bump(); n";
    assert_eq!(run(absent).to_number(), 1.0, "null falls through, so bump() runs");
}

#[test]
fn nullish_assignment_only_assigns_when_nullish() {
    assert_eq!(run("let a = 0; a ??= 7; a").to_number(), 0.0);
    assert_eq!(run("let b = null; b ??= 7; b").to_number(), 7.0);
}

#[test]
fn coalescing_chains_left_to_right() {
    assert_eq!(run("null ?? undefined ?? 3").to_number(), 3.0);
    assert_eq!(run("1 ?? 2 ?? 3").to_number(), 1.0);
}
