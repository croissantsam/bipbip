//! `navigator.clipboard`: the page reads and writes the host's clipboard behind
//! the permission prompt. The engine keeps no clipboard of its own, so the text
//! in these tests lives in the host.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_device as permissions;
use swiftforge_device::{PermissionDecision, PermissionHost, PermissionKind, PermissionRequest};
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

/// A shell clipboard: a write stores what the page asked to write, a read hands
/// back what is stored.
struct ClipboardHost {
    text: RefCell<String>,
    asked: RefCell<Vec<String>>,
}

impl PermissionHost for ClipboardHost {
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
        self.asked
            .borrow_mut()
            .push(request.kind.as_str().to_string());
        match request.kind {
            PermissionKind::ClipboardWrite => {
                // A granted write stores the text the prompt carried.
                *self.text.borrow_mut() = request.detail.clone();
                Some(PermissionDecision::allow())
            }
            PermissionKind::ClipboardRead => {
                Some(PermissionDecision::allow_text(self.text.borrow().clone()))
            }
            _ => Some(PermissionDecision::deny("not a clipboard permission")),
        }
    }
}

#[test]
fn text_written_by_the_page_reads_back_from_the_host_clipboard() {
    let (ctx, mut interp) = setup();
    let host = Rc::new(ClipboardHost {
        text: RefCell::new(String::new()),
        asked: RefCell::new(Vec::new()),
    });
    permissions::set_host(&ctx.state, host.clone());

    run(
        &ctx,
        &mut interp,
        "navigator.clipboard.writeText('hello forge').then(function () { \
           globalThis.__wrote = true; \
         }, function (e) { globalThis.__writeError = String(e); });",
    );

    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__wrote)"), "true");
    assert_eq!(
        host.text.borrow().as_str(),
        "hello forge",
        "the text the page wrote is the text the host stored"
    );

    run(
        &ctx,
        &mut interp,
        "navigator.clipboard.readText().then(function (t) { \
           globalThis.__read = t; \
         }, function (e) { globalThis.__readError = String(e); });",
    );

    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__read)"),
        "hello forge",
        "a read returns the host's clipboard, not an engine copy"
    );
    assert_eq!(
        host.asked.borrow().as_slice(),
        ["clipboard-write", "clipboard-read"]
    );
}

#[test]
fn a_denied_read_rejects_with_not_allowed_and_no_text() {
    let (ctx, mut interp) = setup();

    struct RefusingHost;
    impl PermissionHost for RefusingHost {
        fn ask(&self, _request: &PermissionRequest) -> Option<PermissionDecision> {
            Some(PermissionDecision::deny("the user said no"))
        }
    }
    permissions::set_host(&ctx.state, Rc::new(RefusingHost));

    run(
        &ctx,
        &mut interp,
        "navigator.clipboard.readText().then(function (t) { globalThis.__read = t; }, \
           function (e) { globalThis.__readError = String(e); });",
    );

    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__read)"),
        "undefined",
        "a refused read must not deliver text"
    );
    let error = eval(&ctx, &mut interp, "String(globalThis.__readError)");
    assert!(
        error.contains("NotAllowedError") && error.contains("the user said no"),
        "a refused read must reject with NotAllowedError, got {error:?}"
    );
}
