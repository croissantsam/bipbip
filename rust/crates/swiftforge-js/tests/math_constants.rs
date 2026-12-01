//! `Math.clz32` and the `Math` constants.
//!
//! React's scheduler computes lane bitmasks as `1 << (31 - Math.clz32(x))`.
//! Without `clz32` it falls back to `31 - (Math.log(x) / Math.LN2 | 0)`; if
//! `Math.LN2` is also missing that evaluates to a constant, `clz32` always
//! returns 31, `s` is always 1, and the bitmask loop `a &= ~s` never
//! terminates for any `a` with a higher bit set.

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
    fn get_module_source(&self, _s: &str) -> Option<String> {
        None
    }
}

fn eval_num(src: &str) -> f64 {
    let ctx = Ctx;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run").to_number()
}

#[test]
fn clz32_counts_leading_zero_bits() {
    // ToUint32 semantics: 0 -> 32, and the argument is wrapped to 32 bits.
    assert_eq!(eval_num("Math.clz32(0)"), 32.0);
    assert_eq!(eval_num("Math.clz32(1)"), 31.0);
    assert_eq!(eval_num("Math.clz32(2)"), 30.0);
    assert_eq!(eval_num("Math.clz32(255)"), 24.0);
    assert_eq!(eval_num("Math.clz32(1024)"), 21.0);
    assert_eq!(eval_num("Math.clz32(-1)"), 0.0);
    assert_eq!(eval_num("Math.clz32(4294967296)"), 32.0);
    assert_eq!(eval_num("Math.clz32(NaN)"), 32.0);
    assert_eq!(eval_num("Math.clz32()"), 32.0);
}

#[test]
fn clz32_supports_the_react_lane_mask_pattern() {
    // `31 - clz32(x)` is the index of the highest set bit; React then does
    // `a &= ~(1 << idx)` and requires the loop to make progress.
    let src = "
        var a = 62914560 & -62914561, steps = 0;
        for (var i = 0; a !== 0 && i < 64; i++) {
            var o = 31 - Math.clz32(a);
            var s = 1 << o;
            a = a & ~s;
            steps++;
        }
        steps";
    assert!(eval_num(src) < 64.0, "bitmask loop must terminate");
}

#[test]
fn math_constants_are_present() {
    // `Math.log(x) / Math.LN2` must not be NaN — a missing LN2 silently
    // breaks the clz32 fallback path used by `Math.clz32 ? ... : fallback`.
    for (name, expected) in [
        ("Math.LN2", std::f64::consts::LN_2),
        ("Math.LN10", std::f64::consts::LN_10),
        ("Math.LOG2E", std::f64::consts::LOG2_E),
        ("Math.LOG10E", std::f64::consts::LOG10_E),
        ("Math.SQRT2", std::f64::consts::SQRT_2),
        ("Math.SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
        ("Math.PI", std::f64::consts::PI),
        ("Math.E", std::f64::consts::E),
    ] {
        let got = eval_num(name);
        assert!(
            (got - expected).abs() < 1e-12,
            "{name}: got {got}, want {expected}"
        );
    }
    assert_eq!(eval_num("Math.log(8) / Math.LN2"), 3.0);
}
