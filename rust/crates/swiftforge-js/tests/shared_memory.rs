//! `SharedArrayBuffer` and `Atomics` between two interpreters over one buffer.
//!
//! Why: a worker and a page share a buffer through reference, not by copying
//! it, and an `Atomics` operation is one indivisible read-modify-write. These
//! tests drive two interpreters over the same allocation, which is the host
//! side of the worker path stream 06 builds.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Value};

/// A context with no globals: these tests only need the language.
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

fn interpreter() -> Interpreter<'static> {
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    Interpreter::new(ctx)
}

fn run(interp: &mut Interpreter<'_>, src: &str) -> Value {
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

fn num(interp: &mut Interpreter<'_>, src: &str) -> f64 {
    run(interp, src).to_number()
}

#[test]
fn two_workers_increment_one_shared_counter() {
    // A counter the two sides really share: both views alias the one
    // allocation, so 1000 + 1000 increments must leave 2000, not 1000.
    let mut page = interpreter();
    let sab = run(&mut page, "new SharedArrayBuffer(8)");
    let mut worker = interpreter();
    // Handing the buffer to the second interpreter is what `postMessage` does
    // with a shared buffer: the allocation crosses, nothing is copied.
    page.global().borrow_mut().define("sab".to_string(), sab.clone());
    worker
        .global()
        .borrow_mut()
        .define("sab".to_string(), sab.clone());
    run(
        &mut page,
        "var view = new Int32Array(sab); for (var i = 0; i < 1000; i++) Atomics.add(view, 0, 1);",
    );
    // The page's work stays put while the worker runs: the counter the worker
    // reads is the one the page already raised to 1000.
    assert_eq!(num(&mut worker, "Atomics.load(new Int32Array(sab), 0)"), 1000.0);
    run(
        &mut worker,
        "var view = new Int32Array(sab); for (var i = 0; i < 1000; i++) Atomics.add(view, 0, 1);",
    );
    assert_eq!(num(&mut page, "Atomics.load(view, 0)"), 2000.0);
}

#[test]
fn a_store_through_one_view_is_visible_through_another() {
    // Two views of one buffer are one memory: the second read must not see a
    // private copy of the byte the first view wrote.
    let mut interp = interpreter();
    assert_eq!(
        num(
            &mut interp,
            "var sab = new SharedArrayBuffer(16);\
             var a = new Uint8Array(sab);\
             var b = new Uint8Array(sab);\
             a[7] = 200; b[7];"
        ),
        200.0
    );
}

#[test]
fn an_atomics_operation_reports_the_value_it_replaced() {
    // `Atomics.add` is specified to return the old value, which is what a
    // lock-free algorithm uses as the result of its own increment.
    let mut interp = interpreter();
    assert_eq!(
        num(
            &mut interp,
            "var view = new Int32Array(new SharedArrayBuffer(4));\
             Atomics.store(view, 0, 5); Atomics.add(view, 0, 2);"
        ),
        5.0
    );
    assert_eq!(num(&mut interp, "Atomics.load(view, 0)"), 7.0);
    assert_eq!(
        num(
            &mut interp,
            "Atomics.compareExchange(view, 0, 7, 40); Atomics.load(view, 0);"
        ),
        40.0
    );
}

#[test]
fn a_view_over_shared_memory_covers_only_its_own_slice() {
    // The byte offset and the element count belong to the view, and a write
    // that would leave it does not reach the buffer.
    let mut interp = interpreter();
    assert_eq!(
        num(
            &mut interp,
            "var sab = new SharedArrayBuffer(8);\
             var head = new Uint8Array(sab, 0, 4);\
             var tail = new Uint8Array(sab, 4, 4);\
             head[0] = 1; tail[3] = 9;\
             tail.length * 100 + head[0] + new Uint8Array(sab)[7];"
        ),
        410.0
    );
    assert_eq!(
        num(&mut interp, "var whole = new Uint8Array(sab); whole[3] = 2; whole[3];"),
        2.0
    );
}

#[test]
fn a_non_shared_view_is_rejected_by_atomics() {
    // `Atomics` on an ordinary buffer must throw instead of pretending to be
    // atomic over memory no other agent can see.
    let mut interp = interpreter();
    let prog = swiftforge_js::parse(
        "var plain = new Int32Array(new ArrayBuffer(4));\
         try { Atomics.add(plain, 0, 1); 'no error' } catch (e) { 'threw' }",
    )
    .expect("parse");
    assert_eq!(interp.run(&prog).expect("run").to_string(), "threw");
    let _ = Rc::new(RefCell::new(()));
}
