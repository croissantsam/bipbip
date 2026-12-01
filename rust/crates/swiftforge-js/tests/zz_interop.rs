//! Accessor (getter) property support — required by the webpack runtime's
//! interop helper, which copies a module's exports onto a namespace with
//! `Object.defineProperty(o, k, { get: ... })`.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Object, Value};

struct Ctx;
impl Context for Ctx {
    fn get_global(&self, _name: &str) -> Option<Value> {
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
    fn get_module_source(&self, _spec: &str) -> Option<String> {
        None
    }
}

fn eval(src: &str) -> Value {
    let ctx = Ctx;
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

#[test]
fn getter_returns_value() {
    let v = eval("var o={}; Object.defineProperty(o,'x',{get:()=>5,enumerable:true}); o.x");
    assert_eq!(v.to_number(), 5.0);
}

#[test]
fn getter_is_enumerable() {
    let v = eval(
        "var o={}; Object.defineProperty(o,'x',{get:()=>5,enumerable:true}); Object.keys(o).join(',')",
    );
    assert_eq!(v.to_string(), "x");
}

#[test]
fn interop_helper_copies_via_getters() {
    // Mirrors webpack's `s(o, n)` copy: define `default`, then re-expose each
    // source key through a bound getter. `o.createContext` must resolve.
    let src = "var n={createContext:1,Fragment:2}; var o={}; \
               Object.defineProperty(o,'default',{value:n,enumerable:true}); \
               for(var d of Object.getOwnPropertyNames(n)){ \
                 if(d!=='default')Object.defineProperty(o,d,{get:(x=>n[x]).bind(null,d),enumerable:true}); \
               }; ";
    let v = eval(&format!("{}o.createContext", src));
    assert_eq!(v.to_number(), 1.0);
    let keys = eval(&format!("{}Object.keys(o).join(',')", src));
    assert_eq!(keys.to_string(), "default,createContext,Fragment");
}

#[test]
fn getter_closure_reads_state() {
    let v = eval(
        "var v=7; var o={}; Object.defineProperty(o,'x',{get:()=>v,enumerable:true}); v=9; o.x",
    );
    assert_eq!(v.to_number(), 9.0);
}

#[test]
fn get_own_property_descriptor_reports_accessor() {
    let v = eval(
        "var o={}; Object.defineProperty(o,'x',{get:()=>5,enumerable:true}); \
         typeof Object.getOwnPropertyDescriptor(o,'x').get",
    );
    assert_eq!(v.to_string(), "function");
}

#[test]
fn data_assignment_overrides_accessor() {
    let v = eval(
        "var o={}; Object.defineProperty(o,'x',{get:()=>5,enumerable:true}); o.x=1; o.x",
    );
    assert_eq!(v.to_number(), 1.0);
}