//! `Notification`: one prompt per origin, one delivery per notification.
//!
//! The shell is the only side that can show a notification, so a granted one
//! reaches it through `PermissionHost::deliver_notification` exactly once.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_device as permissions;
use swiftforge_device::{PermissionDecision, PermissionHost, PermissionRequest};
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

/// A shell with a notification centre: it records what it was asked and what it
/// was told to show.
struct CentreHost {
    asked: RefCell<Vec<String>>,
    shown: RefCell<Vec<(String, String)>>,
}

impl PermissionHost for CentreHost {
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
        self.asked.borrow_mut().push(request.detail.clone());
        Some(PermissionDecision::allow())
    }

    fn deliver_notification(&self, title: &str, body: &str) {
        self.shown
            .borrow_mut()
            .push((title.to_string(), body.to_string()));
    }
}

#[test]
fn a_granted_notification_reaches_the_shell_once() {
    let (ctx, mut interp) = setup();
    let host = Rc::new(CentreHost {
        asked: RefCell::new(Vec::new()),
        shown: RefCell::new(Vec::new()),
    });
    permissions::set_host(&ctx.state, host.clone());

    run(
        &ctx,
        &mut interp,
        "globalThis.__shown = 0; \
         globalThis.__n = new Notification('Hi', {body: 'there'}); \
         globalThis.__n.onshow = function () { globalThis.__shown = globalThis.__shown + 1; };",
    );

    assert_eq!(
        host.asked.borrow().as_slice(),
        ["Hi\nthere"],
        "the prompt must carry the text the user is deciding about"
    );
    assert_eq!(
        host.shown.borrow().as_slice(),
        [("Hi".to_string(), "there".to_string())],
        "a granted notification reaches the shell once, not twice"
    );
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__shown)"), "1");
    assert_eq!(
        eval(&ctx, &mut interp, "String(Notification.permission)"),
        "granted",
        "the origin's answer is visible to feature detection"
    );
}

#[test]
fn a_second_notification_does_not_prompt_again_but_is_still_delivered() {
    let (ctx, mut interp) = setup();
    let host = Rc::new(CentreHost {
        asked: RefCell::new(Vec::new()),
        shown: RefCell::new(Vec::new()),
    });
    permissions::set_host(&ctx.state, host.clone());

    run(&ctx, &mut interp, "new Notification('one', {body: 'a'});");
    run(&ctx, &mut interp, "new Notification('two', {body: 'b'});");

    assert_eq!(host.asked.borrow().len(), 1, "one prompt per origin");
    assert_eq!(host.shown.borrow().len(), 2, "two notifications, two posts");
    assert_eq!(host.shown.borrow()[1].0, "two");
}
