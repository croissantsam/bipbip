//! Accessor (getter) property support — required by the webpack runtime's
//! interop helper, which copies a module's exports onto a namespace with
//! `Object.defineProperty(o, k, { get: ... })`.

mod support;

use support::eval;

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