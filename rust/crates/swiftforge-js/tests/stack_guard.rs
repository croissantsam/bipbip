//! The call guard must turn unbounded recursion into a RangeError, not a crash.

mod support;

use support::eval_raw;

#[test]
fn unbounded_recursion_errors_instead_of_overflowing() {
    // This used to abort the process with a stack overflow in debug builds: the
    // depth counter alone did not account for native stack use.
    let err = eval_raw("function f(){ return f(); } f();").expect_err("must not succeed");
    assert!(
        err.message.contains("call stack"),
        "unexpected error: {}",
        err.message
    );
}

#[test]
fn mutual_recursion_is_bounded_too() {
    let err = eval_raw("function a(){ return b(); } function b(){ return a(); } a();")
        .expect_err("must not succeed");
    assert!(err.message.contains("call stack"), "unexpected error: {}", err.message);
}

#[test]
fn ordinary_recursion_still_works() {
    assert_eq!(
        eval_raw("function sum(n){ if (n === 0) return 0; return n + sum(n - 1); } sum(50)")
            .expect("recursion works")
            .to_number(),
        1275.0
    );
}
