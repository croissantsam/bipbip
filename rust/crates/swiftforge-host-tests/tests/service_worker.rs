//! Service worker registration as page script sees it: the scope a worker
//! answers for, the refusals the spec makes, and what controls the document.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::service_worker::ServiceWorkerStore;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(url: &str) -> (WebContext, Interpreter<'static>) {
    setup_with(&ServiceWorkerStore::new(), url)
}

/// A page inside a browser that owns `store`: the registry is the browser's,
/// so two pages of one browser share it (ADR 0058, D5).
fn setup_with(store: &Arc<ServiceWorkerStore>, url: &str) -> (WebContext, Interpreter<'static>) {
    let dom = Rc::new(RefCell::new(parse("<div id='out'></div>")));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(url.to_string());
    ctx.set_service_worker_store(store.clone());
    (WebContext::from_state(ctx.state.clone()), interp)
}

/// What `navigator.serviceWorker.controller` says about this document.
fn controller(ctx: &WebContext, interp: &mut Interpreter<'static>) -> String {
    run(
        ctx,
        interp,
        "document.getElementById('out').textContent = navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled';",
    );
    out(ctx)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn out(ctx: &WebContext) -> String {
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let node = d.get_element_by_id(root, "out").expect("the out element");
    d.text_content(node)
}

/// The registration survives the act of registering: `getRegistration()` answers
/// the same script and scope, the worker reached the activated state, and it
/// controls the page it covers.
#[test]
fn a_registration_is_read_back_for_its_origin() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(&ctx, &mut interp, "navigator.serviceWorker.register('/sw.js');");
    run(
        &ctx,
        &mut interp,
        "\
navigator.serviceWorker.getRegistration().then(function (registration) {
  var active = registration && registration.active ? registration.active.state : 'none';
  var controller = navigator.serviceWorker.controller;
  document.getElementById('out').textContent = [
    registration ? registration.scope : 'missing', active,
    controller ? 'controlled' : 'uncontrolled'
  ].join('|');
});",
    );
    assert_eq!(
        out(&ctx),
        "https://app.test/|activated|controlled",
        "the default scope is the script's directory, the install finished, and that worker controls the page"
    );
}

/// `ready` settles with the registration once a worker activates, which is what
/// a page awaits before it sends a worker a message.
#[test]
fn ready_settles_with_the_activated_registration() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(&ctx, &mut interp, "navigator.serviceWorker.register('/sw.js');");
    run(
        &ctx,
        &mut interp,
        "\
navigator.serviceWorker.ready.then(function (registration) {
  document.getElementById('out').textContent = registration.scope + '|' + registration.active.state;
});",
    );
    assert_eq!(out(&ctx), "https://app.test/|activated");
}

/// A scope outside the script's own directory is the spec's `TypeError`: the
/// worker could never answer for it, so the registration is refused, not
/// silently widened.
#[test]
fn a_scope_outside_the_script_directory_is_refused() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
navigator.serviceWorker.register('/app/sw.js', { scope: '/' }).then(
  function () { document.getElementById('out').textContent = 'registered'; },
  function (error) { document.getElementById('out').textContent = String(error); }
);",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("TypeError"),
        "a scope above the script's directory must be a TypeError, got {answer:?}"
    );
}

/// A worker script on another origin is the spec's `SecurityError`; writing the
/// URL is not a way around the origin check.
#[test]
fn a_cross_origin_script_is_refused() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
navigator.serviceWorker.register('https://other.test/sw.js').then(
  function () { document.getElementById('out').textContent = 'registered'; },
  function (error) { document.getElementById('out').textContent = String(error); }
);",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("SecurityError"),
        "a cross-origin worker script must be a SecurityError, got {answer:?}"
    );
}

/// The registry belongs to the browser, not to the document that registered:
/// an inscription made by one tab controls a document another tab loads later,
/// on another thread. A registry owned by the page would die with the page.
#[test]
fn a_registration_made_in_one_tab_controls_a_later_document() {
    let store = ServiceWorkerStore::new();

    let first_store = store.clone();
    let first = std::thread::spawn(move || {
        let (ctx, mut interp) = setup_with(&first_store, "https://app.test/app/page.html");
        run(
            &ctx,
            &mut interp,
            "navigator.serviceWorker.register('/sw.js', { scope: '/app/' });",
        );
        controller(&ctx, &mut interp)
    });
    assert_eq!(
        first.join().expect("the first tab"),
        "https://app.test/sw.js",
        "the tab that registered controls its own scope"
    );

    let (ctx, mut interp) = setup_with(&store, "https://app.test/app/later.html");
    assert_eq!(
        controller(&ctx, &mut interp),
        "https://app.test/sw.js",
        "a document loaded later, on another thread, is controlled by the registration the first tab made"
    );
}

/// A host that cannot answer is not an empty registry. A dead pipe once read as
/// `null` for `controller` and as `undefined` for `getRegistration()`; the page
/// must see the failure instead.
#[test]
fn a_browser_that_cannot_answer_is_not_an_empty_registry() {
    struct Broken;

    impl swiftforge_webapi::service_worker::ServiceWorkerHost for Broken {
        fn register(
            &self,
            _origin: &swiftforge_origin::Origin,
            _script_url: &str,
            _scope: Option<&str>,
        ) -> Result<swiftforge_webapi::service_worker::WorkerRecord, String> {
            Err("the browser is gone".to_string())
        }
        fn registration(
            &self,
            _origin: &swiftforge_origin::Origin,
        ) -> Result<Option<swiftforge_webapi::service_worker::WorkerRecord>, String> {
            Err("the browser closed the pipe".to_string())
        }
        fn controller_for(
            &self,
            _origin: &swiftforge_origin::Origin,
            _url: &str,
        ) -> Result<Option<swiftforge_webapi::service_worker::WorkerRecord>, String> {
            Err("the browser closed the pipe".to_string())
        }
        fn activate(&self, _origin: &swiftforge_origin::Origin) -> Result<bool, String> {
            Err("the browser closed the pipe".to_string())
        }
        fn unregister(&self, _origin: &swiftforge_origin::Origin) -> Result<bool, String> {
            Err("the browser closed the pipe".to_string())
        }
    }

    let (ctx, mut interp) = setup("https://app.test/page.html");
    ctx.set_service_worker_host(Rc::new(Broken));
    run(
        &ctx,
        &mut interp,
        "\
navigator.serviceWorker.getRegistration().then(
  function () { document.getElementById('out').textContent = 'resolved'; },
  function (error) { document.getElementById('out').textContent = 'rejected|' + error; }
);",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("rejected|") && answer.contains("closed the pipe"),
        "a host that cannot answer must reject getRegistration(), got {answer:?}"
    );

    run(
        &ctx,
        &mut interp,
        "document.getElementById('out').textContent = navigator.serviceWorker.controller ? 'controlled' : 'null';",
    );
    assert_eq!(
        out(&ctx),
        "null",
        "the controller property reads null when the browser cannot answer"
    );
    assert!(
        ctx.state
            .console
            .borrow()
            .iter()
            .any(|line| line.contains("controller could not be read")),
        "the failure must reach the console, not vanish: {:?}",
        ctx.state.console.borrow()
    );
}

/// One worker per origin, and its scope decides which documents it controls:
/// `/app/` covers a page under `/app/` and not a page at the root, even though
/// both are the same origin.
#[test]
fn an_activated_worker_controls_only_its_own_scope() {
    let (root_page, mut interp) = setup("https://app.test/page.html");
    run(
        &root_page,
        &mut interp,
        "navigator.serviceWorker.register('/app/sw.js');",
    );
    run(
        &root_page,
        &mut interp,
        "\
navigator.serviceWorker.getRegistration().then(function (registration) {
  document.getElementById('out').textContent = [
    registration.scope,
    navigator.serviceWorker.controller ? 'controlled' : 'uncontrolled'
  ].join('|');
});",
    );
    assert_eq!(
        out(&root_page),
        "https://app.test/app/|uncontrolled",
        "a worker scoped to /app/ must not control a page at /"
    );

    let (inside, mut interp) = setup("https://app.test/app/page.html");
    run(&inside, &mut interp, "navigator.serviceWorker.register('/app/sw.js');");
    run(
        &inside,
        &mut interp,
        "\
navigator.serviceWorker.getRegistration().then(function (registration) {
  document.getElementById('out').textContent = [
    registration.scope,
    navigator.serviceWorker.controller ? 'controlled' : 'uncontrolled'
  ].join('|');
});",
    );
    assert_eq!(
        out(&inside),
        "https://app.test/app/|controlled",
        "the same registration controls a page inside its scope"
    );
}
