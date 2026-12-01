//! `var` is function-scoped: a `var x` nested in a block/`if`/loop/`try`
//! within a function must be hoisted into that function's scope, not leak to
//! an outer closure binding.
//!
//! Regression: an inner `var i` (inside a `for`/block) was not hoisted, so its
//! `i = ...` assignment wrote through to a module-level function `i`, silently
//! clobbering it to `undefined` (broke React's error-message helper).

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

#[test]
fn nested_var_does_not_clobber_outer_function() {
    // `i` is a module-level function; a nested function declares its own `var i`
    // inside a `for` and assigns it. The outer `i` must remain the function.
    let src = r#"
        function i(x){ return 'msg'+x }
        function user(){
            for (var i = 0; i < 3; i++) { }
            return i
        }
        var inner = user()
        var outer = i(520)
        outer + '|' + inner
    "#;
    assert_eq!(eval(src).unwrap().to_string(), "msg520|3");
}

#[test]
fn nested_var_in_if_block_does_not_leak() {
    let src = r#"
        function i(){ return 'ok' }
        function user(flag){
            if (flag) { var i = 99; i = i + 1 }
            return typeof i
        }
        user(true) + '|' + i()
    "#;
    // Inside user, `var i` is local (number); outside, `i` is still the function.
    assert_eq!(eval(src).unwrap().to_string(), "number|ok");
}

#[test]
fn nested_var_in_try_block_does_not_leak() {
    let src = r#"
        function i(){ return 'fn' }
        function user(){
            try { var i = 1; i = 2 } catch(e){}
            return i
        }
        user() + '|' + i()
    "#;
    assert_eq!(eval(src).unwrap().to_string(), "2|fn");
}

#[test]
fn var_in_catch_block_is_local_to_function() {
    let src = r#"
        function i(){ return 'fn' }
        function user(){
            try { throw 1 } catch(e){ var i = 7 }
            return i
        }
        user() + '|' + i()
    "#;
    assert_eq!(eval(src).unwrap().to_string(), "7|fn");
}