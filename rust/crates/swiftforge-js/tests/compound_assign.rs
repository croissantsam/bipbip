//! Compound assignment: `x += y` reads the current value, applies the binary
//! operator and stores the result back; the expression's value is the new one.
//! The logical forms (`||=`, `&&=`, `??=`) are covered by `logical_assign.rs`
//! and `nullish.rs`.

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
fn adds_numbers_and_concatenates_strings() {
    assert_eq!(run("var x = 1; x += 2; x").to_number(), 3.0);
    assert_eq!(run("var s = 'a'; s += 'b'; s").to_string(), "ab");
    // `+=` is `+`, so a string on either side concatenates.
    assert_eq!(run("var x = 1; x += '2'; x").to_string(), "12");
}

#[test]
fn subtraction_multiplication_division_modulo_and_power() {
    assert_eq!(run("var x = 7; x -= 10; x").to_number(), -3.0);
    assert_eq!(run("var x = 3; x *= 2.5; x").to_number(), 7.5);
    assert_eq!(run("var x = 9; x /= 2; x").to_number(), 4.5);
    // Like `%`, `%=` keeps the sign of the dividend.
    assert_eq!(run("var x = -7; x %= 3; x").to_number(), -1.0);
    assert_eq!(run("var x = 2; x **= 10; x").to_number(), 1024.0);
}

#[test]
fn the_expression_evaluates_to_the_new_value() {
    assert_eq!(run("var x = 1; var y = (x += 4); y * 10 + x").to_number(), 55.0);
}

#[test]
fn member_targets_are_assigned_back() {
    assert_eq!(run("var o = {n: 1}; o.n += 4; o.n").to_number(), 5.0);
    assert_eq!(run("var o = {s: 'x'}; o['s'] += 'y'; o.s").to_string(), "xy");
    assert_eq!(run("var a = [1, 2, 3]; a[1] *= 10; a[1]").to_number(), 20.0);
}

#[test]
fn the_right_hand_side_runs_once() {
    // x * 10 + n is 11 only if `f` ran exactly once.
    let src = "var x = 0; var n = 0; function f() { n = n + 1; return 1; } x += f(); x * 10 + n";
    assert_eq!(run(src).to_number(), 11.0);
}

#[test]
fn a_member_target_is_resolved_once() {
    // JS evaluates the target's object expression once, before the right-hand
    // side: `f` must run once, not once to read and again to store.
    assert_eq!(
        run("var o = {x: 1}; var n = 0; function f() { n = n + 1; return o; } f().x += 1; n * 10 + o.x")
            .to_number(),
        12.0
    );
    // A computed key is evaluated once too: k is 1 and a[1] is 12.
    assert_eq!(
        run("var a = [1, 2]; var k = 0; function key() { k = k + 1; return 1; } a[key()] += 10; k * 100 + a[1]")
            .to_number(),
        112.0
    );
    // Same for the short-circuit forms and `++`.
    assert_eq!(
        run("var o = {x: 1}; var n = 0; function f() { n = n + 1; return o; } f().x ||= 9; f().x++; n * 100 + o.x")
            .to_number(),
        202.0
    );
}
