//! `Worker`: a script in its own realm, and messages both ways.
//!
//! Why this exists: without a worker global, a page could not do work off its
//! own scope at all — `postMessage` had nothing to talk to. The test drives the
//! API the way a page does (`new Worker`, `onmessage`, `postMessage`) and pins
//! that the worker's script ran in a separate realm, that the answer came back
//! through the page's own listener, and that a worker failure reaches the page
//! instead of vanishing.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::MockFetcher;
use swiftforge_webapi::{EventLoop, WebContext};

const PAGE: &str = "https://site.test/app";

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(PAGE.into());
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn eval(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) -> String {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog)
        .expect("script runs")
        .to_string()
}

fn route_worker(fetcher: &mut MockFetcher, source: &str) {
    fetcher.route(
        "https://site.test/worker.js",
        "text/javascript",
        source,
    );
}

#[test]
fn a_worker_posts_a_message_back_to_the_page() {
    let (ctx, mut interp) = setup();
    let mut fetcher = MockFetcher::new();
    route_worker(
        &mut fetcher,
        "onmessage = function (e) { postMessage('pong:' + e.data); };",
    );
    ctx.set_fetcher(Rc::new(fetcher));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage('ping');",
    );

    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__got"),
        "pong:ping",
        "the worker's answer reaches the page's own message handler"
    );
}

#[test]
fn the_worker_runs_in_a_scope_of_its_own() {
    let (ctx, mut interp) = setup();
    let mut fetcher = MockFetcher::new();
    // The worker declares a global the page also declares; a shared realm would
    // make one overwrite the other.
    route_worker(
        &mut fetcher,
        "var shared = 'worker';\nonmessage = function () { postMessage(shared + ':' + typeof document); };",
    );
    ctx.set_fetcher(Rc::new(fetcher));

    run(
        &ctx,
        &mut interp,
        "var shared = 'page';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage(null);",
    );

    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__got"),
        "worker:undefined",
        "the worker's own global wins, and it has no document"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "shared"),
        "page",
        "the worker's declaration never reached the page's scope"
    );
}

#[test]
fn a_worker_that_throws_reaches_the_page_as_an_error() {
    let (ctx, mut interp) = setup();
    let mut fetcher = MockFetcher::new();
    route_worker(&mut fetcher, "postMessage(notDefined);");
    ctx.set_fetcher(Rc::new(fetcher));

    run(
        &ctx,
        &mut interp,
        "globalThis.__why = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onerror = function (e) { globalThis.__why = e.message; };",
    );

    let why = eval(&ctx, &mut interp, "globalThis.__why");
    assert!(
        why.contains("notDefined"),
        "the failure names the missing binding, got {why:?}"
    );
}

#[test]
fn a_worker_script_from_another_origin_is_refused() {
    let (ctx, mut interp) = setup();
    run(
        &ctx,
        &mut interp,
        "try { new Worker('https://other.test/worker.js'); globalThis.__why = 'opened'; }\n\
         catch (e) { globalThis.__why = String(e && e.message || e); }",
    );
    let why = eval(&ctx, &mut interp, "String(globalThis.__why)");
    assert!(
        why.contains("same origin") || why.contains("own origin"),
        "a cross-origin worker script must be refused, got {why}"
    );
}
