//! MutationObserver conformance (subset).

use swiftforge_webapi::WebContext;

fn ctx_with(html: &str) -> &'static WebContext {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    let c = WebContext::new_with_dom(dom);
    Box::leak(Box::new(c))
}

#[test]
fn mutation_observer_api_shape() {
    let ctx = ctx_with("<div id='x'></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse("typeof MutationObserver === 'function'").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}

#[test]
fn mutation_observer_take_records_returns_array() {
    let ctx = ctx_with("<div id='x'></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse("let mo = new MutationObserver(function(){}); mo.takeRecords().length === 0").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}
