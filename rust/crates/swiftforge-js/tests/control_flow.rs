//! Completion propagation: `break`/`continue` must escape `try`/`catch`/
//! `finally` and reach the enclosing loop.
//!
//! Regression: the `try` executor coerced `Break`/`Continue` to `Normal`, so
//! React's `a: do { try { ... break a; } catch {} } while(1)` never exited and
//! spun until the interpreter's loop guard fired.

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
    eval(src)
        .unwrap_or_else(|e| panic!("{src}: {e}"))
        .to_number()
}

fn strval(src: &str) -> String {
    eval(src)
        .unwrap_or_else(|e| panic!("{src}: {e}"))
        .to_string()
}

#[test]
fn break_escapes_try_block() {
    assert_eq!(
        num("var n=0; do { n++; try { if(n>2) break; } catch(e){} } while(1); n"),
        3.0
    );
}

#[test]
fn labeled_break_escapes_try_in_do_while() {
    // The exact React scheduler shape.
    assert_eq!(
        num("var n=0; a: do { try { n++; if(n>2) break a; } catch(e){} } while(1); n"),
        3.0
    );
}

#[test]
fn break_from_catch_block_reaches_loop() {
    assert_eq!(
        num("var n=0; a: do { try { throw 1 } catch(e){ n++; if(n>2) break a } } while(1); n"),
        3.0
    );
}

#[test]
fn continue_escapes_try_block() {
    // `continue` skips the rest of the body (including `m++`), so both n and
    // m only advance on i = 0, 2, 4.
    assert_eq!(
        strval(
            "var n=0, m=0; for(var i=0;i<5;i++){ try { if(i%2) continue; n++ } catch(e){} m++ } n+','+m"
        ),
        "3,3"
    );
}

#[test]
fn break_through_finally_reaches_loop() {
    assert_eq!(
        num("var n=0; a: do { n++; try { if(n>2) break a } finally { } } while(1); n"),
        3.0
    );
}

#[test]
fn finally_break_overrides_pending_completion() {
    // `break` in the `finally` block wins over the try's own `break`, and the
    // `finally` body runs first (+10), so n is 1 + 10.
    assert_eq!(
        num("var n=0; a: do { n++; try { break a } finally { n+=10 } } while(1); n"),
        11.0
    );
}

#[test]
fn return_escapes_try_block() {
    assert_eq!(num("function f(){ try { return 7 } catch(e){} return 0 } f()"), 7.0);
}

#[test]
fn labeled_break_out_of_nested_loops() {
    // `break outer` exits both loops at i=0,j=1, so the inner body ran once (j=0).
    assert_eq!(
        num("var n=0; outer: for(var i=0;i<3;i++){ for(var j=0;j<3;j++){ if(j==1) break outer; n++ } } n"),
        1.0
    );
}

#[test]
fn thrown_error_still_reaches_catch_after_break_change() {
    // Ensure the break propagation didn't break normal catch handling.
    assert_eq!(num("var r=0; try { throw new Error('x') } catch(e){ r=5 } r"), 5.0);
}

#[test]
fn else_branch_runs_when_the_test_is_false() {
    assert_eq!(
        strval("var s=''; if (0) { s += 'then' } else { s += 'else' } s"),
        "else"
    );
    assert_eq!(
        strval("var s=''; if (1) { s += 'then' } else { s += 'else' } s"),
        "then"
    );
}

#[test]
fn else_if_chain_takes_the_first_true_branch() {
    assert_eq!(
        strval(
            "function grade(n){ if (n>90) { return 'A' } else if (n>80) { return 'B' } else { return 'C' } } \
             grade(95) + grade(85) + grade(10)"
        ),
        "ABC"
    );
}
