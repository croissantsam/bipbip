//! Generator semantics: laziness, resumption with a sent value, `return`,
//! `throw`, `finally`, and independent instances.

use swiftforge_js::{Context, Interpreter, Value};

struct TestCtx;

impl Context for TestCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn eval(src: &str) -> String {
    let ctx = TestCtx;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    match interp.run(&prog) {
        Ok(v) => v.to_string(),
        Err(e) => panic!("run error: {}", e),
    }
}

#[test]
fn calling_a_generator_does_not_run_the_body_and_next_resumes_it() {
    // `after-call` proves `g()` is lazy; the body starts only at the first
    // `.next()`, and the second/third resumes continue after each `yield`
    // with the value handed to `.next()`.
    let out = eval(
        "var log = []; \
         function* g(){ \
             log.push('start'); \
             var a = yield 1; \
             log.push('got:' + a); \
             var b = yield 2; \
             log.push('got:' + b); \
             return 'end'; \
         } \
         var it = g(); \
         log.push('after-call'); \
         var first = it.next(); \
         var second = it.next('A'); \
         var third = it.next('B'); \
         var fourth = it.next(); \
         [log.join(','), first.value, first.done, second.value, second.done, \
          third.value, third.done, fourth.value, fourth.done].join('|')",
    );
    assert_eq!(
        out,
        "after-call,start,got:A,got:B|1|false|2|false|end|true||true"
    );
}

#[test]
fn yield_resumes_inside_operators_and_call_arguments() {
    // The suspension point is inside an expression, not just a statement: the
    // continuation must rebuild the expression around the sent value.
    let out = eval(
        "function* sum(){ return 1 + (yield 2); } \
         function twice(x){ return x * 2; } \
         function* call(){ return twice(yield 5); } \
         var a = sum(); var b = call(); \
         var a1 = a.next(); var b1 = b.next(); \
         var a2 = a.next(41); var b2 = b.next(21); \
         [a1.value, a1.done, a2.value, a2.done, b1.value, b2.value, b2.done].join('|')",
    );
    assert_eq!(out, "2|false|42|true|5|42|true");
}

#[test]
fn generators_are_independent_and_loop_over_yields() {
    let out = eval(
        "function* nums(){ var i = 0; while (i < 3) { yield i; i++; } } \
         var a = nums(); var b = nums(); \
         a.next(); a.next(); b.next(); \
         [a.next().value, b.next().value, a.next().done].join('|')",
    );
    assert_eq!(out, "2|1|true");
}

#[test]
fn throw_is_caught_at_the_suspension_point_and_finally_runs() {
    let out = eval(
        "var log = []; \
         function* g(){ \
             try { yield 1; yield 2; } \
             catch (e) { yield 'caught:' + e; } \
             finally { log.push('finally'); } \
             return 'end'; \
         } \
         var it = g(); \
         var a = it.next(); \
         var b = it.throw('boom'); \
         var c = it.next(); \
         [a.value, a.done, b.value, b.done, c.value, c.done, log.join(',')].join('|')",
    );
    assert_eq!(out, "1|false|caught:boom|false|end|true|finally");
}

#[test]
fn an_uncaught_throw_reaches_the_caller() {
    let out = eval(
        "function* g(){ yield 1; } \
         var it = g(); it.next(); \
         var caught = 'none'; \
         try { it.throw('boom'); } catch (e) { caught = e; } \
         var after = it.next(); \
         [caught, after.done, it.next().done].join('|')",
    );
    assert_eq!(out, "boom|true|true");
}

#[test]
fn return_runs_finally_and_a_yielding_finally_can_suspend_it() {
    let out = eval(
        "function* g(){ \
             try { yield 1; } \
             finally { yield 'cleanup'; } \
         } \
         var it = g(); \
         var a = it.next(); \
         var b = it.return('R'); \
         var c = it.next(); \
         [a.value, b.value, b.done, c.value, c.done].join('|')",
    );
    assert_eq!(out, "1|cleanup|false|R|true");
}

#[test]
fn return_before_the_first_next_does_not_enter_the_body() {
    let out = eval(
        "var ran = 0; \
         function* g(){ try { ran = ran + 1; yield 1; } finally { ran = ran + 10; } } \
         var it = g(); \
         var r = it.return(9); \
         [ran, r.value, r.done, it.next().done].join('|')",
    );
    assert_eq!(out, "0|9|true|true");
}

#[test]
fn a_generator_object_is_its_own_iterator_and_has_no_own_keys() {
    let out = eval(
        "function* g(){ yield 1; } \
         var it = g(); \
         [typeof it.next, typeof it.return, typeof it.throw, \
          it[Symbol.iterator]() === it, Object.keys(it).length].join('|')",
    );
    assert_eq!(out, "function|function|function|true|0");
}

#[test]
fn this_is_captured_when_the_generator_is_created() {
    let out = eval(
        "var o = { x: 7, *g(){ yield typeof this + ':' + this.x + ':' + (this === o); } }; \
         var f = o.g; \
         var direct = o.g(); \
         var via_call = f.call(o); \
         [direct.next().value, via_call.next().value, typeof f].join('|')",
    );
    assert_eq!(out, "object:7:true|object:7:true|function");
}

#[test]
fn labeled_for_let_loops_keep_their_block_scope() {
    let out = eval(
        "function* g(){ \
             outer: for (let i = 0; i < 3; i++) { \
                 if (i === 1) { continue outer; } \
                 yield i; \
             } \
         } \
         var it = g(); \
         var a = it.next(); var b = it.next(); var c = it.next(); \
         [a.value, a.done, b.value, b.done, c.value, c.done].join('|')",
    );
    assert_eq!(out, "0|false|2|false||true");
}

#[test]
fn a_try_block_in_a_generator_scopes_its_own_declarations() {
    // Async functions use the same try executor: a `let` in the try block must
    // shadow an outer binding, not overwrite it (see the async Next client).
    let out = eval(
        "function* g(){ let v = 'fn'; try { let v = 'try'; yield 1; } finally { let v = 'fin'; } return v; } \
         var it = g(); var a = it.next(); var b = it.next(); [a.value, b.value].join('|')",
    );
    assert_eq!(out, "1|fn");
}

#[test]
fn a_generator_is_not_a_constructor() {
    let out = eval(
        "function* g(){ yield 1; } \
         var msg = 'none'; \
         try { new g(); } catch (e) { msg = e.name + ':' + (e.message.indexOf('not a constructor') !== -1); } \
         msg",
    );
    assert_eq!(out, "TypeError:true");
}

#[test]
fn async_generators_fail_loudly() {
    let out = eval(
        "var msg = 'none'; \
         async function* g(){ yield 1; } \
         try { g(); } catch (e) { msg = e.name + ':' + (e.message.indexOf('async generators') === 0); } \
         msg",
    );
    assert_eq!(out, "TypeError:true");
}
