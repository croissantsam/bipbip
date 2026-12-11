//! Error objects expose a V8-style `stack` string.
//!
//! React's error formatter reads `error.stack.trim()`; without a `stack`
//! property that threw "undefined is not a function" inside React's
//! error-reporting path (masking the real error).

mod support;

use support::eval_result;

#[test]
fn error_has_stack_string() {
    let v = eval_result("var e = new Error('boom'); typeof e.stack").unwrap();
    assert_eq!(v.to_string(), "string");
}

#[test]
fn error_stack_can_be_trimmed() {
    // The exact React formatter pattern: `error.stack.trim()`.
    let v = eval_result("var e = new TypeError('bad'); e.stack.trim().length > 0").unwrap();
    assert!(v.is_truthy());
}

#[test]
fn error_stack_includes_name_and_message() {
    let v = eval_result("var e = new RangeError('oops'); e.stack").unwrap();
    let s = v.to_string();
    assert!(s.contains("RangeError"), "stack missing name: {s}");
    assert!(s.contains("oops"), "stack missing message: {s}");
}