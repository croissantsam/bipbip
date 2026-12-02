//! Web Storage is per origin: same origin shares, different origins (and
//! opaque origins) do not. Phase 1 of ADR 0010.

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn local_storage_is_keyed_by_origin() {
    let (ctx, mut interp) = setup();

    ctx.set_page_url("https://a.example/".into());
    run(&ctx, &mut interp, "localStorage.setItem('k', 'one');");

    // Another origin must not see the value.
    ctx.set_page_url("https://b.example/".into());
    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('k') !== null) { throw new Error('leaked to b'); }",
    );

    // The original origin sees it again, including from another path.
    ctx.set_page_url("https://a.example/other/page".into());
    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('k') !== 'one') { throw new Error('lost for a'); }",
    );
}

#[test]
fn scheme_is_part_of_the_origin() {
    let (ctx, mut interp) = setup();

    ctx.set_page_url("https://secure.example/".into());
    run(&ctx, &mut interp, "localStorage.setItem('token', 'x');");

    ctx.set_page_url("http://secure.example/".into());
    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('token') !== null) { throw new Error('scheme leak'); }",
    );
}

#[test]
fn session_storage_is_separate_from_local_storage() {
    let (ctx, mut interp) = setup();
    ctx.set_page_url("https://a.example/".into());

    run(&ctx, &mut interp, "localStorage.setItem('k', 'local');");
    run(&ctx, &mut interp, "sessionStorage.setItem('k', 'session');");

    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('k') !== 'local') { throw new Error('local overwritten'); }",
    );
    run(
        &ctx,
        &mut interp,
        "if (sessionStorage.getItem('k') !== 'session') { throw new Error('session overwritten'); }",
    );
}

#[test]
fn opaque_origins_do_not_share_storage() {
    let (ctx, mut interp) = setup();

    ctx.set_page_url("file:///tmp/one.html".into());
    run(&ctx, &mut interp, "localStorage.setItem('k', 'one');");

    // A second opaque origin is a different origin: it must not inherit data.
    ctx.set_page_url("file:///tmp/two.html".into());
    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('k') !== null) { throw new Error('opaque leak'); }",
    );
}

#[test]
fn storage_works_before_any_navigation() {
    // No document origin yet: storage must stay coherent within the object
    // rather than throwing or losing writes immediately.
    let (ctx, mut interp) = setup();
    run(&ctx, &mut interp, "localStorage.setItem('k', 'v');");
    run(
        &ctx,
        &mut interp,
        "if (localStorage.getItem('k') !== 'v') { throw new Error('write lost'); }",
    );
}
