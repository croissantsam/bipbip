use std::time::Instant;
use swiftforge_js::{Context, Interpreter, Value};

struct Ctx;
impl Context for Ctx {
    fn get_global(&self, _n: &str) -> Option<Value> { None }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> { None }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool { false }
    fn call_method(&self, _t: &Value, _m: &str, _a: Vec<Value>) -> Option<swiftforge_js::Result<Value>> { None }
    fn get_module_source(&self, _s: &str) -> Option<String> { None }
}

#[test]
fn zz_bench() {
    let src = std::fs::read_to_string("/tmp/sf_entry.js").unwrap();
    println!("ZZ| bundle {} bytes", src.len());
    for i in 0..3 {
        let t = Instant::now();
        let prog = swiftforge_js::parse(&src).unwrap();
        let parse = t.elapsed();
        let stmts = prog.body.len();
        let ctx = Ctx;
        let mut interp = Interpreter::new(&ctx);
        let t = Instant::now();
        let r = interp.run(&prog);
        println!("ZZ| #{} parse {:?} ({stmts} stmts) | run {:?} ok={}", i, parse, t.elapsed(), r.is_ok());
    }
}
