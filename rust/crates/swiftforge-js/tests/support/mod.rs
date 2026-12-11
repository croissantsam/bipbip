//! Shared host contexts and `eval` helpers for the `swiftforge-js` integration
//! tests. Each test file pulls this in with `mod support;`.
//!
//! The host is deliberately small: `swiftforge-js` must provide the language
//! and the built-ins itself, so the tests give it a `console.log` capture, ES
//! module sources, and nothing else.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Context, Function, Interpreter, Object, Value};

/// A host with no globals at all: the engine must provide everything itself.
pub struct NoHost;

impl Context for NoHost {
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
    fn get_module_source(&self, _spec: &str) -> Option<String> {
        None
    }
}

/// A host with a `console.log` capture and optional ES module sources.
pub struct TestHost {
    logs: Rc<RefCell<Vec<String>>>,
    modules: HashMap<String, String>,
}

impl TestHost {
    pub fn new() -> TestHost {
        TestHost {
            logs: Rc::new(RefCell::new(Vec::new())),
            modules: HashMap::new(),
        }
    }

    pub fn with_modules(modules: &[(&str, &str)]) -> TestHost {
        let mut host = TestHost::new();
        for (spec, source) in modules {
            host.modules.insert(spec.to_string(), source.to_string());
        }
        host
    }

    /// The `console.log` lines captured so far.
    pub fn logs(&self) -> Vec<String> {
        self.logs.borrow().clone()
    }
}

impl Context for TestHost {
    fn get_global(&self, name: &str) -> Option<Value> {
        if name != "console" {
            return None;
        }
        let logs = self.logs.clone();
        let obj = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
        obj.as_object().borrow_mut().set(
            "log",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _this, args| {
                let parts: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                logs.borrow_mut().push(parts.join(" "));
                Ok(Value::Undefined)
            })))),
        );
        Some(obj)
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
    fn get_module_source(&self, spec: &str) -> Option<String> {
        self.modules.get(spec).cloned()
    }
}

fn run(host: &TestHost, src: &str) -> Result<Value, String> {
    let mut interp = Interpreter::new(host);
    let prog = swiftforge_js::parse(src).map_err(|e| e.to_string())?;
    interp.run(&prog).map_err(|e| e.to_string())
}

/// Evaluate with a `console.log` host and no modules; panic on any error.
pub fn eval(src: &str) -> Value {
    eval_result(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// Evaluate with a `console.log` host and no modules, keeping the error text.
pub fn eval_result(src: &str) -> Result<Value, String> {
    run(&TestHost::new(), src)
}

/// `eval`, read as a number.
pub fn eval_num(src: &str) -> f64 {
    eval(src).to_number()
}

/// `eval`, read as a string.
pub fn eval_str(src: &str) -> String {
    eval(src).to_string()
}

/// Evaluate with the named ES modules available to `import`.
pub fn eval_with_modules(src: &str, modules: &[(&str, &str)]) -> Value {
    run(&TestHost::with_modules(modules), src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// Evaluate and return the captured `console.log` lines, joined with `|`.
pub fn eval_logs(src: &str) -> String {
    let host = TestHost::new();
    run(&host, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    host.logs().join("|")
}

/// Evaluate in a host with no globals and return the engine's error unchanged
/// (the stack-guard tests read `err.message`).
pub fn eval_raw(src: &str) -> swiftforge_js::Result<Value> {
    let host = NoHost;
    let mut interp = Interpreter::new(&host);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog)
}
