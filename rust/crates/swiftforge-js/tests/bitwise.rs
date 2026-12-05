//! Bitwise operators, including the unsigned `>>>`: JS runs them on int32
//! values, so `1 << 31` is negative and `-1 >>> 0` is 2^32 - 1.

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
fn and_or_xor_not_use_int32() {
    assert_eq!(run("5 & 3").to_number(), 1.0);
    assert_eq!(run("5 | 3").to_number(), 7.0);
    assert_eq!(run("5 ^ 3").to_number(), 6.0);
    assert_eq!(run("~0").to_number(), -1.0);
    assert_eq!(run("~-1").to_number(), 0.0);
}

#[test]
fn left_shift_wraps_into_int32() {
    assert_eq!(run("1 << 4").to_number(), 16.0);
    // 1 << 31 is the sign bit: the result is int32, not 2^31.
    assert_eq!(run("1 << 31").to_number(), -2147483648.0);
    // The shift count is taken modulo 32, as in JS.
    assert_eq!(run("1 << 32").to_number(), 1.0);
}

#[test]
fn right_shifts_differ_on_the_sign_bit() {
    assert_eq!(run("-8 >> 1").to_number(), -4.0, ">> keeps the sign");
    assert_eq!(run("-1 >>> 0").to_number(), 4294967295.0, ">>> is unsigned");
    assert_eq!(run("-1 >>> 28").to_number(), 15.0);
    assert_eq!(run("-1 >> 28").to_number(), -1.0);
}

#[test]
fn operands_wrap_into_int32() {
    // Rust's float-to-int casts saturate, which is not ToInt32: 2^32 must wrap
    // to 0, and a fraction truncates towards zero.
    assert_eq!(run("4294967295 | 0").to_number(), -1.0);
    assert_eq!(run("~4294967295").to_number(), 0.0);
    assert_eq!(run("2147483648 >> 0").to_number(), -2147483648.0);
    assert_eq!(run("1 << 33").to_number(), 2.0, "the count is mod 32");
    assert_eq!(run("0.9 | 0").to_number(), 0.0);
    assert_eq!(run("-1.9 | 0").to_number(), -1.0);
    // NaN and the infinities become 0.
    assert_eq!(run("(0 / 0) | 0").to_number(), 0.0);
    assert_eq!(run("(1 / 0) >> 0").to_number(), 0.0);
}

#[test]
fn bitwise_assignment_persists() {
    assert_eq!(run("var x = 1; x |= 6; x").to_number(), 7.0);
    assert_eq!(run("var x = 7; x &= 3; x").to_number(), 3.0);
    assert_eq!(run("var x = 1; x <<= 3; x").to_number(), 8.0);
    assert_eq!(run("var x = -1; x >>>= 28; x").to_number(), 15.0);
}
