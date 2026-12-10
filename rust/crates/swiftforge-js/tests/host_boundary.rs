//! Why: WebAssembly is a Web API, and the split moved it out of the engine
//! (ADR 0047). A bare `Interpreter` is the engine only, so this test fails the
//! day someone reinstalls the global inside `swiftforge-js`. The host side is
//! pinned by `swiftforge-webapi/tests/wasm.rs`.

use swiftforge_js::{Context, Interpreter, Value};

struct NoCtx;

impl Context for NoCtx {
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

#[test]
fn the_engine_installs_no_web_api_global() {
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    let mut interp = Interpreter::new(ctx);
    let prog = swiftforge_js::parse("typeof WebAssembly").expect("parse");
    assert_eq!(interp.run(&prog).expect("run").to_string(), "undefined");
}
