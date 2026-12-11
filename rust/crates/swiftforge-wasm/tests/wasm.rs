//! WebAssembly end to end: this crate's decoder, instantiator and interpreter,
//! driven through the `WebAssembly` global a page sees. The host installs the
//! global (`swiftforge-webapi/tests/wasm.rs` pins that path for a page).
//!
//! Why: a page that ships a `.wasm` module must get the same answer a browser
//! gives, from the binary bytes, with no host engine and no shortcut. The
//! modules here are hand-assembled so the test does not depend on a toolchain,
//! and each byte is the format's own encoding.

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

fn interpreter() -> Interpreter<'static> {
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    let mut interp = Interpreter::new(ctx);
    // This crate owns the global now: the engine installs no Web API by itself.
    swiftforge_wasm::install(&mut interp);
    interp
}

fn run(interp: &mut Interpreter<'_>, src: &str) -> Value {
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

/// `(module (func (export "add") (param i32 i32) (result i32) local.get 0
/// local.get 1 i32.add))`.
const ADD: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, // magic, version 1
    0x01, 0x07, 0x01, 0x60, 0x02, 0x7F, 0x7F, 0x01, 0x7F, // type (i32 i32) -> i32
    0x03, 0x02, 0x01, 0x00, // one function of type 0
    0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00, // export "add"
    0x0A, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6A, 0x0B, // body
];

/// A module with one page of memory: `poke`, `grow`, `peek`, and the memory
/// itself exported.
const MEMORY: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00,
    // types: (i32 i32) -> (), (i32) -> i32
    0x01, 0x0B, 0x02, 0x60, 0x02, 0x7F, 0x7F, 0x00, 0x60, 0x01, 0x7F, 0x01, 0x7F,
    // three functions: type 0, type 1, type 1
    0x03, 0x04, 0x03, 0x00, 0x01, 0x01,
    // one memory, minimum one page
    0x05, 0x03, 0x01, 0x00, 0x01,
    // exports: memory, poke, grow, peek
    0x07, 0x1F, 0x04, 0x06, 0x6D, 0x65, 0x6D, 0x6F, 0x72, 0x79, 0x02, 0x00, 0x04,
    0x70, 0x6F, 0x6B, 0x65, 0x00, 0x00, 0x04, 0x67, 0x72, 0x6F, 0x77, 0x00, 0x01,
    0x04, 0x70, 0x65, 0x65, 0x6B, 0x00, 0x02,
    // code
    0x0A, 0x1A, 0x03, 0x09, 0x00, 0x20, 0x00, 0x20, 0x01, 0x36, 0x02, 0x00, 0x0B,
    0x06, 0x00, 0x20, 0x00, 0x40, 0x00, 0x0B, 0x07, 0x00, 0x20, 0x00, 0x28, 0x02,
    0x00, 0x0B,
];

/// `(module (import "env" "twice" (func (param i32) (result i32)))
/// (func (export "run") (param i32) (result i32) local.get 0 call 0))`.
const HOST_IMPORT: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x06, 0x01, 0x60, 0x01, 0x7F, 0x01, 0x7F,
    0x02, 0x0D, 0x01, 0x03, 0x65, 0x6E, 0x76, 0x05, 0x74, 0x77, 0x69, 0x63, 0x65,
    0x00, 0x00,
    0x03, 0x02, 0x01, 0x00,
    0x07, 0x07, 0x01, 0x03, 0x72, 0x75, 0x6E, 0x00, 0x01,
    0x0A, 0x08, 0x01, 0x06, 0x00, 0x20, 0x00, 0x10, 0x00, 0x0B,
];

/// `(module (func (export "add64") (param i64 i64) (result i64)
/// local.get 0 local.get 1 i64.add))`.
const ADD64: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x07, 0x01, 0x60, 0x02, 0x7E, 0x7E, 0x01, 0x7E, // type (i64 i64) -> i64
    0x03, 0x02, 0x01, 0x00,
    0x07, 0x09, 0x01, 0x05, 0x61, 0x64, 0x64, 0x36, 0x34, 0x00, 0x00, // export "add64"
    0x0A, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x7C, 0x0B,
];

/// `(module (import "env" "plus64" (func (param i64) (result i64)))
/// (func (export "run64") (param i64) (result i64) local.get 0 call 0))`.
const HOST_IMPORT_I64: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x0B, 0x02, 0x60, 0x01, 0x7E, 0x01, 0x7E, 0x60, 0x01, 0x7E, 0x01, 0x7E,
    0x02, 0x0E, 0x01, 0x03, 0x65, 0x6E, 0x76, 0x06, 0x70, 0x6C, 0x75, 0x73, 0x36,
    0x34, 0x00, 0x00,
    0x03, 0x02, 0x01, 0x01,
    0x07, 0x09, 0x01, 0x05, 0x72, 0x75, 0x6E, 0x36, 0x34, 0x00, 0x01,
    0x0A, 0x08, 0x01, 0x06, 0x00, 0x20, 0x00, 0x10, 0x00, 0x0B,
];

/// `(module (global (export "g") i64 (i64.const 9007199254740993)))`, which is
/// `2^53 + 1`: a number could not hold it.
const I64_GLOBAL: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00,
    0x06, 0x0D, 0x01, 0x7E, 0x00, 0x42, 0x81, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80,
    0x10, 0x0B,
    0x07, 0x05, 0x01, 0x01, 0x67, 0x03, 0x00, // export "g"
];

fn bytes_literal(bytes: &[u8]) -> String {
    let list: Vec<String> = bytes.iter().map(|b| b.to_string()).collect();
    format!("new Uint8Array([{}])", list.join(","))
}

#[test]
fn an_exported_add_returns_the_sum_of_its_two_arguments() {
    let mut interp = interpreter();
    let src = format!(
        "var module = new WebAssembly.Module({});\
         var exports = new WebAssembly.Instance(module, {{}}).exports;\
         exports.add(40, 2);",
        bytes_literal(ADD)
    );
    assert_eq!(run(&mut interp, &src).to_number(), 42.0);
}

#[test]
fn memory_grown_by_the_module_is_visible_to_its_js_import() {
    // The module writes through its own `i32.store`, then a JS `DataView` reads
    // the same bytes; `grow` raises the byte length JS sees by one page.
    let mut interp = interpreter();
    let src = format!(
        "var exports = new WebAssembly.Instance(new WebAssembly.Module({}), {{}}).exports;\
         exports.poke(8, 1234);\
         var before = exports.memory.byteLength;\
         var old = exports.grow(1);\
         before + ':' + old + ':' + exports.memory.byteLength + ':' + exports.peek(8) + ':' + \
         new DataView(exports.memory).getInt32(8, true);",
        bytes_literal(MEMORY)
    );
    assert_eq!(
        run(&mut interp, &src).to_string(),
        "65536:1:131072:1234:1234"
    );
}

#[test]
fn a_module_calls_the_js_function_it_imports() {
    let mut interp = interpreter();
    let src = format!(
         "var instance = new WebAssembly.Instance(new WebAssembly.Module({}), {{\
            env: {{ twice: function (n) {{ return n * 2; }} }}\
         }});\
         instance.exports.run(21);",
        bytes_literal(HOST_IMPORT)
    );
    assert_eq!(run(&mut interp, &src).to_number(), 42.0);
}

#[test]
fn an_i64_crosses_the_boundary_as_a_bigint() {
    // 2^53 + 1 is the first integer a double cannot hold: the module's own
    // `i64.add` keeps it, so the answer proves the value never became a number.
    let mut interp = interpreter();
    let src = format!(
        "var exports = new WebAssembly.Instance(new WebAssembly.Module({}), {{}}).exports;\
         var out = exports.add64(9007199254740993n, 1n);\
         typeof out + ':' + out + ':' + exports.add64(-1n, 0n);",
        bytes_literal(ADD64)
    );
    assert_eq!(
        run(&mut interp, &src).to_string(),
        "bigint:9007199254740994:-1"
    );
}

#[test]
fn an_exported_i64_global_is_a_bigint() {
    let mut interp = interpreter();
    let src = format!(
        "var exports = new WebAssembly.Instance(new WebAssembly.Module({}), {{}}).exports;\
         typeof exports.g + ':' + exports.g;",
        bytes_literal(I64_GLOBAL)
    );
    assert_eq!(
        run(&mut interp, &src).to_string(),
        "bigint:9007199254740993"
    );
}

#[test]
fn an_i64_argument_that_is_a_number_is_refused() {
    // The JS API refuses the conversion: a page that passes a number is told so
    // instead of getting a rounded integer.
    let mut interp = interpreter();
    let src = format!(
        "var exports = new WebAssembly.Instance(new WebAssembly.Module({}), {{}}).exports;\
         exports.add64(1, 2n);",
        bytes_literal(ADD64)
    );
    let prog = swiftforge_js::parse(&src).expect("parse");
    let err = interp.run(&prog).expect_err("a number argument");
    assert!(err.to_string().contains("BigInt"), "{err}");
}

#[test]
fn a_host_function_imported_for_an_i64_parameter_reads_a_bigint() {
    let mut interp = interpreter();
    let src = format!(
        "var seen = '';\
         var inst = new WebAssembly.Instance(new WebAssembly.Module({}), {{\
            env: {{ plus64: function (v) {{ seen = typeof v + ':' + v; return v * 2n; }} }}\
         }});\
         var out = inst.exports.run64(21n);\
         seen + '|' + out + '|' + typeof out;",
        bytes_literal(HOST_IMPORT_I64)
    );
    assert_eq!(run(&mut interp, &src).to_string(), "bigint:21|42|bigint");
}

#[test]
fn validate_accepts_a_real_module_and_rejects_a_truncated_one() {
    let mut interp = interpreter();
    let good = bytes_literal(ADD);
    let mut truncated = ADD.to_vec();
    truncated.truncate(30);
    let bad = bytes_literal(&truncated);
    let src = format!(
        "WebAssembly.validate({good}) + ':' + WebAssembly.validate({bad})"
    );
    assert_eq!(run(&mut interp, &src).to_string(), "true:false");
}

#[test]
fn a_module_that_cannot_be_decoded_reports_why() {
    // A decoder that returned a half-module would be worse than this error: the
    // page must see a CompileError it can catch, naming the construct.
    let mut interp = interpreter();
    let src = format!(
        "try {{ new WebAssembly.Module({}) ; 'no error' }} catch (e) {{ String(e) }}",
        bytes_literal(&[0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, 0x04, 0x01, 0x00])
    );
    let msg = run(&mut interp, &src).to_string();
    assert!(
        msg.contains("CompileError") && msg.contains("table"),
        "unexpected message: {msg}"
    );
}
