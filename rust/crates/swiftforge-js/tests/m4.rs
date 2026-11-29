//! M4 modern-JS tests: promises, async/await, arrows, templates, modules.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Object, Value};

struct Ctx {
    logs: Rc<RefCell<Vec<String>>>,
    modules: Rc<RefCell<std::collections::HashMap<String, String>>>,
}

impl Context for Ctx {
    fn get_global(&self, name: &str) -> Option<Value> {
        if name == "console" {
            let logs = self.logs.clone();
            let obj = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
            obj.as_object().borrow_mut().set(
                "log",
                Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                    move |_i, _t, args| {
                        let parts: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                        logs.borrow_mut().push(parts.join(" "));
                        Ok(Value::Undefined)
                    },
                )))),
            );
            return Some(obj);
        }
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
    fn get_module_source(&self, spec: &str) -> Option<String> {
        self.modules.borrow().get(spec).cloned()
    }
}

fn eval(src: &str) -> Value {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::new())),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

#[test]
fn arrow_functions() {
    assert_eq!(eval("let f = (a, b) => a + b; f(2, 3)").to_number(), 5.0);
    assert_eq!(eval("let sq = x => x * x; sq(4)").to_number(), 16.0);
}

#[test]
fn template_literals() {
    assert_eq!(eval("let n = 5; `val=${n}`").to_string(), "val=5");
    assert_eq!(eval("`a${1+1}b`").to_string(), "a2b");
}

#[test]
fn promise_then_runs() {
    // Promise.resolve(10).then(x => x+1) -> final value via a captured var.
    let v = eval(
        "let out = 0; Promise.resolve(10).then(function(x){ out = x + 1; }); out",
    );
    assert_eq!(v.to_number(), 11.0);
}

#[test]
fn promise_chain_order() {
    // The trailing identifier is re-read after microtasks drain, so it observes
    // the final state set by the last .then.
    let v = eval(
        "let out = ''; \
         Promise.resolve(1).then(function(x){ return x+1; }) \
                           .then(function(x){ out = 'v' + x; }); \
         out",
    );
    assert_eq!(v.to_string(), "v2");
}

#[test]
fn new_promise_executor() {
    let v = eval(
        "let out = 0; \
         let p = new Promise(function(resolve){ resolve(42); }); \
         p.then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 42.0);
}

#[test]
fn async_function_returns_promise() {
    let v = eval(
        "async function f(){ return 7; } \
         let out = 0; f().then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 7.0);
}

#[test]
fn await_fulfilled() {
    let v = eval(
        "async function f(){ let x = await Promise.resolve(5); return x + 1; } \
         let out = 0; f().then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 6.0);
}

#[test]
fn promise_catch() {
    let v = eval(
        "let out = ''; \
         Promise.reject('err').catch(function(e){ out = e; }); out",
    );
    assert_eq!(v.to_string(), "err");
}

#[test]
fn es_module_import() {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::from([(
            "math".to_string(),
            "export function add(a,b){ return a+b; } export const PI = 3;".to_string(),
        )]))),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse("import { add, PI } from 'math'; add(2, PI)").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 5.0);
}

#[test]
fn default_export_import() {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::from([(
            "m".to_string(),
            "export default 99;".to_string(),
        )]))),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse("import m from 'm'; m").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 99.0);
}

#[test]
fn math_builtins() {
    assert_eq!(eval("Math.floor(3.7)").to_number(), 3.0);
    assert_eq!(eval("Math.max(1, 5, 2)").to_number(), 5.0);
    assert!(eval("Math.PI").to_number() > 3.14);
}

#[test]
fn json_stringify_object() {
    let s = eval("JSON.stringify({a: 1, b: 'x'})").to_string();
    assert!(s.contains("\"a\":1"), "got {s}");
    assert!(s.contains("\"b\":\"x\""), "got {s}");
}

#[test]
fn object_keys_basic() {
    let v = eval("Object.keys({a: 1, b: 2}).length");
    assert_eq!(v.to_number(), 2.0);
}

#[test]
fn array_push_pop() {
    assert_eq!(eval("let a = [1]; a.push(2); a.length").to_number(), 2.0);
    assert_eq!(eval("let a = [1,2]; a.pop()").to_number(), 2.0);
}