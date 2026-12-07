//! The DOM event model as a page sees it: `dispatchEvent` from script, the
//! three phases, the third `addEventListener` argument, and what an event
//! reports about itself.

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse(html);
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn text_of(ctx: &WebContext, id: &str) -> String {
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let node = d.get_element_by_id(root, id).expect("element");
    d.text_content(node)
}

fn attribute(ctx: &WebContext, id: &str, name: &str) -> String {
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let node = d.get_element_by_id(root, id).expect("element");
    d.node(node).attributes().get(name).unwrap_or("").to_string()
}

/// `node.dispatchEvent(event)` from a script runs the real phases: the target,
/// then its ancestors while `event.bubbles` is set — and not when it is unset.
#[test]
fn a_script_can_dispatch_an_event_that_bubbles() {
    let (ctx, mut interp) = setup(
        "<div id='outer'><div id='inner'></div></div><div id='out'></div>",
    );
    let prog = swiftforge_js::parse(
        "let outer = document.getElementById('outer'); \
         let inner = document.getElementById('inner'); \
         let out = document.getElementById('out'); \
         let log = []; \
         inner.addEventListener('ping', function(e){ log.push('inner:' + e.eventPhase); }); \
         outer.addEventListener('ping', function(e){ log.push('outer:' + e.eventPhase + ':' + e.target.id); }); \
         let ok = inner.dispatchEvent(new CustomEvent('ping', {bubbles: true})); \
         let quiet = 0; \
         outer.addEventListener('quiet', function(){ quiet = quiet + 1; }); \
         inner.dispatchEvent(new Event('quiet')); \
         out.textContent = String(ok) + '|' + log.join(',') + '|' + String(quiet);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "true|inner:2,outer:3:inner|0",
        "dispatchEvent from script reaches the target then bubbles to the ancestor, and a non-bubbling event stays on the target"
    );
}

/// `dispatchEvent` answers `false` exactly when a listener cancelled a
/// cancelable event; `preventDefault` on a non-cancelable one does nothing.
#[test]
fn dispatch_event_returns_false_when_default_prevented() {
    let (ctx, mut interp) = setup("<button id='b'></button><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); \
         b.addEventListener('x', function(e){ e.preventDefault(); }); \
         let cancelable = b.dispatchEvent(new Event('x', {cancelable: true})); \
         let plain = b.dispatchEvent(new Event('x')); \
         let untouched = b.dispatchEvent(new Event('y', {cancelable: true})); \
         document.getElementById('out').textContent = \
             String(cancelable) + '|' + String(plain) + '|' + String(untouched);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "false|true|true",
        "a cancelled cancelable event answers false, and preventDefault is inert on a non-cancelable one"
    );
}

/// `document` is an event target: it has the three methods, listens, receives
/// the events its descendants bubble, and can be the target of a dispatch.
#[test]
fn document_has_a_real_listener_api() {
    let (ctx, mut interp) = setup("<div id='b'></div><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "let out = document.getElementById('out'); \
         let b = document.getElementById('b'); \
         let log = []; \
         function doc(e){ log.push('doc:' + e.type + ':' + e.currentTarget.nodeType); } \
         document.addEventListener('ping', doc); \
         b.addEventListener('ping', function(e){ log.push('b:' + e.eventPhase); }); \
         b.dispatchEvent(new Event('ping', {bubbles: true})); \
         document.dispatchEvent(new Event('ping')); \
         document.removeEventListener('ping', doc); \
         document.dispatchEvent(new Event('ping')); \
         out.textContent = typeof document.addEventListener + '|' \
             + typeof document.removeEventListener + '|' \
             + typeof document.dispatchEvent + '|' + log.join(',');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "function|function|function|b:2,doc:ping:9,doc:ping:9",
        "document listens for its own events and for the ones a descendant bubbles, and removeEventListener really unregisters"
    );
}

/// A `once` listener is removed before it runs, so its throw neither repeats it
/// nor stops the listeners after it.
#[test]
fn a_once_listener_runs_once_even_when_it_throws() {
    let (ctx, mut interp) = setup("<button id='b'></button><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); \
         let n = 0; let m = 0; \
         b.addEventListener('t', function(){ n = n + 1; throw new Error('boom'); }, {once: true}); \
         b.addEventListener('t', function(){ m = m + 1; }); \
         b.dispatchEvent(new Event('t')); \
         b.dispatchEvent(new Event('t')); \
         document.getElementById('out').textContent = n + '|' + m;",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "1|2",
        "the once listener ran a single time despite its throw, and the listener registered after it still ran on both dispatches"
    );
}

/// `passive` mutes `preventDefault` without an error, so the dispatch is not
/// cancelled.
#[test]
fn a_passive_listener_cannot_prevent_default() {
    let (ctx, mut interp) = setup("<button id='b'></button><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); \
         let seen = ''; \
         b.addEventListener('t', function(e){ \
             e.preventDefault(); \
             seen = String(e.defaultPrevented); \
         }, {passive: true}); \
         let ok = b.dispatchEvent(new Event('t', {cancelable: true})); \
         document.getElementById('out').textContent = String(ok) + '|' + seen;",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "true|false",
        "a passive listener's preventDefault neither throws nor cancels the event"
    );
}

/// `composedPath()` is the running dispatch's path: the target first, then each
/// ancestor up to the root of the same tree.
#[test]
fn composed_path_lists_the_target_and_its_ancestors() {
    let (ctx, mut interp) = setup(
        "<div id='outer'><div id='inner'></div></div><div id='out'></div>",
    );
    let prog = swiftforge_js::parse(
        "let inner = document.getElementById('inner'); \
         inner.addEventListener('t', function(e){ \
             let p = e.composedPath(); \
             document.getElementById('out').textContent = p.length + ':' \
                 + p[0].id + ':' + p[1].id + ':' + p[2].tagName + ':' \
                 + p[p.length - 1].nodeType; \
         }); \
         inner.dispatchEvent(new Event('t'));",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        text_of(&ctx, "out"),
        "5:inner:outer:BODY:9",
        "the path runs target, its ancestors through body, then the document the tree belongs to"
    );
}

/// An event a script constructs is not trusted; one the host raises is.
#[test]
fn a_script_created_event_is_not_trusted() {
    let (ctx, mut interp) = setup("<button id='b'></button><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); \
         let out = document.getElementById('out'); \
         out.setAttribute('log', ''); \
         b.addEventListener('h', function(e){ \
             out.setAttribute('log', (out.getAttribute('log') || '') + String(e.isTrusted) + ','); \
         }); \
         out.setAttribute('scripted', String(new Event('h').isTrusted)); \
         b.dispatchEvent(new Event('h'));",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    // The host's own dispatch of the same event type is trusted.
    let b = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "b").unwrap()
    };
    EventLoop::dispatch(&mut interp, &ctx, b, "h");
    assert_eq!(
        attribute(&ctx, "out", "scripted"),
        "false",
        "a script-constructed event reports isTrusted false"
    );
    assert_eq!(
        attribute(&ctx, "out", "log"),
        "false,true,",
        "the listener sees false for the script's dispatch and true for the host's"
    );
}
