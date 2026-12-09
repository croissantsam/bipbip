//! `F.prototype = obj` is the one function property that is not a static
//! property: `new F()` builds the instance from it, and `instanceof` walks it.
//! ES5-style inheritance (`Rgb.prototype = new Color`) depends on the write
//! landing in the same slot the constructor reads; before this test existed the
//! assignment was stored as a plain static, so every instance came out with the
//! *empty* default prototype and its methods (`o.rgb()`) were undefined.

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
}

#[test]
fn an_assigned_prototype_object_is_the_instance_prototype() {
    let ctx = Ctx;
    let mut it = Interpreter::new(&ctx);
    let src = r#"
out = "";
function Base() {}
Base.prototype.rgb = function () { return "rgb"; };
function Rgb() {}
Rgb.prototype = new Base();
Rgb.prototype.constructor = Rgb;
var c = new Rgb();
out += "inst=" + (c instanceof Base) + " ";
out += "rgb=" + (typeof c.rgb) + " ";
function P() {}
P.prototype = { greet: function () { return "hi"; } };
var p = new P();
out += "greet=" + (typeof p.greet) + " ";
out += "call=" + (p.greet ? p.greet() : "n/a") + " ";
// A primitive assignment is ignored, per the spec.
function Q() {}
Q.prototype = 3;
out += "prim=" + (typeof (new Q()));
"#;
    let p = swiftforge_js::parse(src).expect("parse");
    it.run(&p).expect("run");
    let out = it
        .global()
        .borrow()
        .get("out")
        .map(|v| v.to_string())
        .unwrap_or_default();
    assert_eq!(
        out,
        "inst=true rgb=function greet=function call=hi prim=object"
    );
}
