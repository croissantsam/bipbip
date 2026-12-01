//! Labeled `break` / `continue`.
//!
//! Regression: labels were stripped by the parser, so `break label` became a
//! plain `break` and broke the *innermost* loop/block instead of the labeled
//! statement. In React's commitDeletionEffects this made
//! `a: { for (…){ if (Bi(c)) { d=c; break a } … } throw Error(160) }` fall
//! through to the `throw` (the `break a` only exited the `for`), surfacing as
//! "Minified React error #160".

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

fn eval(src: &str) -> Result<Value, String> {
    let ctx = Ctx;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).map_err(|e| e.to_string())?;
    interp.run(&prog).map_err(|e| e.to_string())
}

fn num(src: &str) -> f64 {
    eval(src).unwrap_or_else(|e| panic!("{src}: {e}")).to_number()
}

#[test]
fn labeled_break_exits_labeled_block_not_inner_loop() {
    // The exact React shape: `break a` must leave the block, skipping the throw.
    let src = r#"
        var d = null, threw = false;
        a: {
            for (var c = 3; c !== 0; ) {
                if (c === 3) { d = c; break a }
                c = 0
            }
            threw = true
        }
        d + '|' + threw
    "#;
    assert_eq!(eval(src).unwrap().to_string(), "3|false");
}

#[test]
fn labeled_break_out_of_nested_loops() {
    let src = r#"
        var n = 0;
        outer: for (var i = 0; i < 3; i++) {
            for (var j = 0; j < 3; j++) {
                if (j === 1) break outer;
                n++
            }
        }
        n
    "#;
    // break outer exits both loops at i=0,j=1 → inner ran j=0 once → n=1.
    assert_eq!(num(src), 1.0);
}

#[test]
fn labeled_continue_targets_outer_loop() {
    // `continue outer` jumps to the outer loop's update, skipping the inner loop.
    let src = r#"
        var n = 0;
        outer: for (var i = 0; i < 4; i++) {
            for (var j = 0; j < 4; j++) {
                if (i % 2 === 0) continue outer;
                n++
            }
        }
        n
    "#;
    // i=0,2 skip via continue outer; i=1,3 run inner loop 4× each → 8.
    assert_eq!(num(src), 8.0);
}

#[test]
fn unlabeled_break_still_breaks_innermost() {
    let src = r#"
        var n = 0;
        for (var i = 0; i < 5; i++) {
            for (var j = 0; j < 5; j++) { if (j === 1) break; n++ }
        }
        n
    "#;
    // inner runs j=0,1 → n++ once per i, 5 i's → 5.
    assert_eq!(num(src), 5.0);
}

#[test]
fn labeled_break_inside_try_skips_throw() {
    let src = r#"
        var r = 'no';
        a: { try { break a } finally {} r = 'yes' }
        r
    "#;
    assert_eq!(eval(src).unwrap().to_string(), "no");
}