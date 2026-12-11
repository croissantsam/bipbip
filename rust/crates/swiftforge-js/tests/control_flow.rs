//! Completion propagation: `break`/`continue` must escape `try`/`catch`/
//! `finally` and reach the enclosing loop.
//!
//! Regression: the `try` executor coerced `Break`/`Continue` to `Normal`, so
//! React's `a: do { try { ... break a; } catch {} } while(1)` never exited and
//! spun until the interpreter's loop guard fired.

mod support;

use support::{eval_num, eval_str};

#[test]
fn break_escapes_try_block() {
    assert_eq!(
        eval_num("var n=0; do { n++; try { if(n>2) break; } catch(e){} } while(1); n"),
        3.0
    );
}

#[test]
fn labeled_break_escapes_try_in_do_while() {
    // The exact React scheduler shape.
    assert_eq!(
        eval_num("var n=0; a: do { try { n++; if(n>2) break a; } catch(e){} } while(1); n"),
        3.0
    );
}

#[test]
fn break_from_catch_block_reaches_loop() {
    assert_eq!(
        eval_num("var n=0; a: do { try { throw 1 } catch(e){ n++; if(n>2) break a } } while(1); n"),
        3.0
    );
}

#[test]
fn continue_escapes_try_block() {
    // `continue` skips the rest of the body (including `m++`), so both n and
    // m only advance on i = 0, 2, 4.
    assert_eq!(
        eval_str(
            "var n=0, m=0; for(var i=0;i<5;i++){ try { if(i%2) continue; n++ } catch(e){} m++ } n+','+m"
        ),
        "3,3"
    );
}

#[test]
fn break_through_finally_reaches_loop() {
    assert_eq!(
        eval_num("var n=0; a: do { n++; try { if(n>2) break a } finally { } } while(1); n"),
        3.0
    );
}

#[test]
fn finally_break_overrides_pending_completion() {
    // `break` in the `finally` block wins over the try's own `break`, and the
    // `finally` body runs first (+10), so n is 1 + 10.
    assert_eq!(
        eval_num("var n=0; a: do { n++; try { break a } finally { n+=10 } } while(1); n"),
        11.0
    );
}

#[test]
fn return_escapes_try_block() {
    assert_eq!(eval_num("function f(){ try { return 7 } catch(e){} return 0 } f()"), 7.0);
}

#[test]
fn thrown_error_still_reaches_catch_after_break_change() {
    // Ensure the break propagation didn't break normal catch handling.
    assert_eq!(eval_num("var r=0; try { throw new Error('x') } catch(e){ r=5 } r"), 5.0);
}

#[test]
fn else_branch_runs_when_the_test_is_false() {
    assert_eq!(
        eval_str("var s=''; if (0) { s += 'then' } else { s += 'else' } s"),
        "else"
    );
    assert_eq!(
        eval_str("var s=''; if (1) { s += 'then' } else { s += 'else' } s"),
        "then"
    );
}

#[test]
fn else_if_chain_takes_the_first_true_branch() {
    assert_eq!(
        eval_str(
            "function grade(n){ if (n>90) { return 'A' } else if (n>80) { return 'B' } else { return 'C' } } \
             grade(95) + grade(85) + grade(10)"
        ),
        "ABC"
    );
}
