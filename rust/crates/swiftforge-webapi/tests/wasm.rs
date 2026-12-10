//! Why: the JS engine stopped installing `WebAssembly` (ADR 0047), so the host
//! must install it for every page it runs. This test pins that host path: a
//! module reaches a page through the normal engine path, not through the
//! engine's own builtins.

use swiftforge_webapi::WebContext;

/// `(module (func (export "add") (param i32 i32) (result i32) local.get 0
/// local.get 1 i32.add))`, the bytes of the format's own encoding.
const ADD: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, // magic, version 1
    0x01, 0x07, 0x01, 0x60, 0x02, 0x7F, 0x7F, 0x01, 0x7F, // type (i32 i32) -> i32
    0x03, 0x02, 0x01, 0x00, // one function of type 0
    0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00, // export "add"
    0x0A, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6A, 0x0B, // body
];

#[test]
fn the_page_sees_webassembly_through_the_normal_engine_path() {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(
        "<div></div>",
    )));
    let ctx: &'static WebContext = Box::leak(Box::new(WebContext::new_with_dom(dom)));
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let list: Vec<String> = ADD.iter().map(|b| b.to_string()).collect();
    let src = format!(
        "var m = new WebAssembly.Module(new Uint8Array([{}]));\
         var e = new WebAssembly.Instance(m, {{}}).exports;\
         typeof WebAssembly + ':' + e.add(40, 2)",
        list.join(",")
    );
    let prog = swiftforge_js::parse(&src).unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(out, "object:42");
}
