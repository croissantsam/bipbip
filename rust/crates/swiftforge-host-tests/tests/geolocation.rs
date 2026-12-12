//! `navigator.geolocation` reports the fix the host measured, and nothing when
//! the host refused or had no fix. The renderer has no location source of its
//! own (ADR 0010), so every value here came from a `PermissionHost`.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_device as permissions;
use swiftforge_device::{HostPosition, PermissionDecision, PermissionHost, PermissionRequest};
use swiftforge_webapi::{EventLoop, WebContext};

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url("https://site.test/app".into());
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

/// A host that answers every prompt with one fixed decision, and counts them.
struct FixHost {
    decision: PermissionDecision,
    asked: RefCell<Vec<String>>,
}

impl PermissionHost for FixHost {
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
        self.asked
            .borrow_mut()
            .push(request.kind.as_str().to_string());
        Some(self.decision.clone())
    }
}

fn fix_host(decision: PermissionDecision) -> Rc<FixHost> {
    Rc::new(FixHost {
        decision,
        asked: RefCell::new(Vec::new()),
    })
}

#[test]
fn a_granted_position_request_reports_the_host_position() {
    let (ctx, mut interp) = setup();
    let host = fix_host(PermissionDecision::allow_position(HostPosition {
        latitude: 51.5,
        longitude: -0.12,
        accuracy: 12.0,
    }));
    permissions::set_host(&ctx.state, host.clone());

    run(
        &ctx,
        &mut interp,
        "navigator.geolocation.getCurrentPosition(function (p) { \
           globalThis.__lat = p.coords.latitude; \
           globalThis.__lon = p.coords.longitude; \
           globalThis.__acc = p.coords.accuracy; \
         }, function (e) { globalThis.__err = e.code; });",
    );

    assert_eq!(host.asked.borrow().as_slice(), ["geolocation"]);
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__lat)"), "51.5");
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__lon)"), "-0.12");
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__acc)"), "12");
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__err)"),
        "undefined",
        "a granted request must not report an error"
    );
}

#[test]
fn a_denied_position_request_reports_permission_denied_and_no_fix() {
    let (ctx, mut interp) = setup();
    let host = fix_host(PermissionDecision::deny("the user said no"));
    permissions::set_host(&ctx.state, host);

    run(
        &ctx,
        &mut interp,
        "navigator.geolocation.getCurrentPosition(function (p) { \
           globalThis.__lat = p.coords.latitude; \
         }, function (e) { \
           globalThis.__code = e.code; globalThis.__message = e.message; \
         });",
    );

    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__code)"), "1");
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__message)"),
        "the user said no"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__lat)"),
        "undefined",
        "a refused request must not deliver a position"
    );
}

#[test]
fn an_allowed_request_with_no_fix_reports_position_unavailable() {
    // The host allowed the request but measured nothing: the page must hear
    // "unavailable" (2), not "denied" (1) — the user did not refuse.
    let (ctx, mut interp) = setup();
    permissions::set_host(&ctx.state, fix_host(PermissionDecision::allow()));

    run(
        &ctx,
        &mut interp,
        "navigator.geolocation.getCurrentPosition(function () { globalThis.__fix = 1; }, \
           function (e) { globalThis.__code = e.code; });",
    );

    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__code)"), "2");
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__fix)"), "undefined");
}

#[test]
fn a_second_request_from_the_same_origin_does_not_prompt_again() {
    let (ctx, mut interp) = setup();
    let host = fix_host(PermissionDecision::allow_position(HostPosition {
        latitude: 1.0,
        longitude: 2.0,
        accuracy: 5.0,
    }));
    permissions::set_host(&ctx.state, host.clone());
    let ask = "navigator.geolocation.getCurrentPosition(function () {}, function () {});";

    run(&ctx, &mut interp, ask);
    run(&ctx, &mut interp, ask);

    assert_eq!(
        host.asked.borrow().len(),
        1,
        "the origin's answer is remembered: one prompt, two requests"
    );
}
