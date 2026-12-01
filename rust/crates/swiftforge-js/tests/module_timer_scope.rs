//! A function declared in a module-factory closure must remain reachable when
//! invoked later from a timer (the React scheduler shape: `setTimeout(ie)`
//! where `ie` eventually calls a sibling helper).
//!
//! Regression guard for closure capture across the timer/event-loop boundary.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Value};

#[derive(Default)]
struct Ctx {
    timers: Rc<RefCell<Vec<Value>>>,
}
impl Context for Ctx {
    fn get_global(&self, name: &str) -> Option<Value> {
        if name == "setTimeout" {
            let t = self.timers.clone();
            return Some(Value::Function(Rc::new(swiftforge_js::Function::Native(
                Box::new(move |_i, _t, a| {
                    t.borrow_mut()
                        .push(a.first().cloned().unwrap_or(Value::Undefined));
                    Ok(Value::Number(1.0))
                }),
            ))));
        }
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

fn run_and_drain(src: &str) -> Result<String, String> {
    let ctx = Ctx::default();
    let timers = ctx.timers.clone();
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).map_err(|e| e.to_string())?;
    interp.run(&prog).map_err(|e| e.to_string())?;
    let cb = timers.borrow().first().cloned();
    match cb {
        Some(cb) => interp
            .invoke(Value::Undefined, cb, vec![])
            .map(|v| v.to_string())
            .map_err(|e| e.to_string()),
        None => Ok("no-timer".to_string()),
    }
}

#[test]
fn sibling_function_visible_from_timer_function_factory() {
    let src = r#"
        var t = function(f){ f({}) };
        t(function(e){
            function i(x){ return 'msg'+x }
            function rc(){ return i(520) }
            setTimeout(rc)
        });
    "#;
    assert_eq!(run_and_drain(src).unwrap(), "msg520");
}

#[test]
fn sibling_function_visible_from_timer_arrow_factory() {
    let src = r#"
        var t = function(f){ f({}) };
        t((e)=>{
            function i(x){ return 'msg'+x }
            function rc(){ return i(520) }
            setTimeout(rc)
        });
    "#;
    assert_eq!(run_and_drain(src).unwrap(), "msg520");
}