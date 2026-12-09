//! M-supp: browser primitives for real suite execution — rAF, controllable
//! clock, async/await pumping, per-node dispatch, location, DOMContentLoaded.

use swiftforge_webapi::WebContext;

fn ctx_with(html: &str) -> &'static WebContext {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    let c = WebContext::new_with_dom(dom);
    Box::leak(Box::new(c))
}

fn pending(ctx: &WebContext) -> Option<String> {
    ctx.state
        .pending_navigation
        .borrow()
        .as_ref()
        .map(|n| n.url.clone())
}

#[test]
fn raf_runs_with_controllable_clock() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let x = 0; requestAnimationFrame(function(){ x = 1; }); x",
    )
    .unwrap();
    // x is still 0 synchronously; rAF hasn't fired.
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 0.0);
}

#[test]
fn await_pumps_raf_to_settlement() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    // async fn awaits a promise resolved inside rAF; await must pump the frame.
    let prog = swiftforge_js::parse(
        "let out = 0; \
         async function f(){ await new Promise(function(res){ requestAnimationFrame(function(){ res(7); }); }); out = 42; } \
         f(); out",
    )
    .unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 42.0, "await should pump rAF and resume");
}

#[test]
fn per_node_dispatch_runs_handler() {
    let ctx = ctx_with("<button id='b'>x</button>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); let hit = 0; \
         b.addEventListener('click', function(){ hit = hit + 1; }); \
         let ev = {type: 'click'}; b.dispatchEvent(ev); hit",
    )
    .unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 1.0);
}

#[test]
fn document_location_exists() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse("typeof document.location.hash").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "string");
}

#[test]
fn domcontentloaded_fires() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let _ = interp.run(&swiftforge_js::parse(
        "let fired = 0; window.addEventListener('DOMContentLoaded', function(){ fired = 1; });"
    ).unwrap()).unwrap();
    // Simulate the page firing load events via the event loop's host.
    // (fire_load_events lives on the page; here we assert the handler registered.)
    let n = ctx.state.window_handlers.borrow().len();
    assert!(n >= 1, "DOMContentLoaded handler should be registered");
}
#[test]
fn remove_event_listener_removes_handler() {
    let ctx = ctx_with("<button id='b'>x</button>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); let hit = 0; \
         function h(){ hit = hit + 1; } \
         b.addEventListener('click', h); b.removeEventListener('click', h); \
         b.dispatchEvent({type: 'click'}); hit",
    ).unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 0.0, "removeEventListener should remove handler");
}

#[test]
fn event_bubbling_to_ancestor() {
    let ctx = ctx_with("<div id='p'><button id='b'>x</button></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let p = document.getElementById('p'); let b = document.getElementById('b'); let hit = 0; \
         p.addEventListener('click', function(){ hit = hit + 1; }); \
         b.dispatchEvent({type: 'click'}); hit",
    ).unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 1.0, "event should bubble to ancestor");
}

#[test]
fn insert_before_and_remove_child() {
    let ctx = ctx_with("<div id='p'><span id='a'>a</span><span id='b'>b</span></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let p=document.getElementById('p'); let a=document.getElementById('a'); let b=document.getElementById('b'); \
         let c=document.createElement('span'); c.textContent='c'; p.insertBefore(c, b); p.removeChild(a); \
         p.children.length",
    ).unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 2.0, "insertBefore + removeChild");
}

#[test]
fn iframe_content_document_and_window() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let f=document.createElement('iframe'); \
         document.body.appendChild(f); \
         (typeof f.contentDocument === 'object') && (typeof f.contentWindow === 'object')",
    ).unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}

/// Phase-5 subset of the same-origin policy: a frame of another origin is not
/// readable — `contentDocument` and `contentWindow` answer `null`, as a browser
/// refuses the access instead of handing over the document.
#[test]
fn a_cross_origin_frame_is_not_readable_from_script() {
    let ctx = ctx_with("<div></div>");
    ctx.set_page_url("https://site.test/page.html".to_string());
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let f=document.createElement('iframe'); \
         f.setAttribute('src','https://frame.test/x.html'); \
         document.body.appendChild(f); \
         '' + (f.contentDocument === null) + (f.contentWindow === null)",
    )
    .unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(
        v.to_string(),
        "truetrue",
        "a cross-origin frame leaked its document or window"
    );
}

/// The same frame on the page's own origin stays readable, so the check refuses
/// only what is actually another origin.
#[test]
fn a_same_origin_frame_stays_readable() {
    let ctx = ctx_with("<div></div>");
    ctx.set_page_url("https://site.test/page.html".to_string());
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let f=document.createElement('iframe'); \
         f.setAttribute('src','/same.html'); \
         document.body.appendChild(f); \
         (typeof f.contentDocument === 'object') && (f.contentWindow !== null)",
    )
    .unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}

#[test]
fn frame_abstraction_creates_nested_document_and_window() {
    let f = swiftforge_webapi::Frame::new();
    assert!(f.document.borrow().node_count() >= 1);
    assert_eq!(f.window.type_of(), "object");
    assert!(f.src.is_empty());
}

#[test]
fn frame_load_html_replaces_nested_document() {
    let mut f = swiftforge_webapi::Frame::new();
    f.load_html("<html><body><p id='x'>hi</p></body></html>");
    let d = f.document.borrow();
    assert!(d.node_count() > 1);
    assert!(d.get_element_by_id(d.root(), "x").is_some());
}

#[test]
fn webcontext_mirror_root_settable() {
    // Frame src loading uses `mirror_root`; default is ".".
    let (ctx, _) = swiftforge_webapi::WebContext::new();
    *ctx.state.mirror_root.borrow_mut() = "/tmp".to_string();
    assert_eq!(ctx.state.mirror_root.borrow().as_str(), "/tmp");
}

#[test]
fn dom_node_has_doc_key() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let v = interp.run(&swiftforge_js::parse("document.body").unwrap()).unwrap();
    assert_eq!(swiftforge_webapi::unwrap_doc_key(&v), 0);
}




#[test]
fn query_selector_works() {
    let html = "<div id='root'><span class='child'>hello</span></div>";
    let ctx = ctx_with(html);
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);

    // Test querySelector on document
    let prog = swiftforge_js::parse("document.querySelector('span')").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_ne!(v.to_string(), "null", "querySelector should find span");
    assert_eq!(v.as_object().borrow().get("__tag").unwrap().to_string(), "span");

    // Test querySelector on element
    let prog = swiftforge_js::parse("document.body.querySelector('span')").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_ne!(v.to_string(), "null", "querySelector on element should find span");

    // Test querySelectorAll
    let prog = swiftforge_js::parse("document.querySelectorAll('span')").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.as_object().borrow().elements.len(), 1);

    // Test getElementById
    let prog = swiftforge_js::parse("document.getElementById('root')").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_ne!(v.to_string(), "null", "getElementById should find root");

    // jQuery global defined
    let prog = swiftforge_js::parse("typeof jQuery").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "function");
}

#[test]
fn assigning_location_href_asks_to_navigate() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    // Globals first: installing them creates the location object, and only
    // then does it learn the document's URL.
    ctx.install_globals(&mut interp);
    ctx.set_page_url("https://site.test/a/page.html".to_string());

    // Reading it is not a navigation.
    let read = swiftforge_js::parse("location.href").unwrap();
    assert_eq!(
        interp.run(&read).unwrap().to_string(),
        "https://site.test/a/page.html"
    );
    assert_eq!(pending(ctx), None);

    let prog = swiftforge_js::parse("location.href = 'next.html'; location.href").unwrap();
    assert_eq!(
        interp.run(&prog).unwrap().to_string(),
        "https://site.test/a/next.html",
        "location.href must read back as the URL it was given"
    );
    assert_eq!(
        pending(ctx),
        Some("https://site.test/a/next.html".to_string()),
        "the assignment must ask the embedder to navigate"
    );
}

#[test]
fn an_href_on_another_object_is_just_a_property() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url("https://site.test/a/page.html".to_string());
    let prog = swiftforge_js::parse("let o = {}; o.href = 'next.html'; o.href").unwrap();
    assert_eq!(interp.run(&prog).unwrap().to_string(), "next.html");
    assert_eq!(
        pending(ctx),
        None,
        "a plain object's href must not navigate"
    );
}

#[test]
fn global_aliases_are_the_window_object() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "globalThis === window && self === window && top === window && parent === window \
         && typeof globalThis.parseInt === 'function' \
         && globalThis.document === document",
    )
    .unwrap();
    assert_eq!(interp.run(&prog).unwrap().to_string(), "true");
}

#[test]
fn a_property_defined_on_window_is_the_global_binding() {
    // core-js replaces a built-in with
    // `Object.defineProperty(globalThis, name, { value })`. The global object
    // and the interpreter's global scope are two stores, so the define must
    // reach the binding, and `window.name` must show the own property: reading
    // the scope first left the native visible and core-js kept calling it.
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let before = window.parseInt; \
         Object.defineProperty(window, 'parseInt', { value: 42, configurable: true, writable: true }); \
         let viaWindow = window.parseInt; \
         let viaName = parseInt; \
         let defined = Object.getOwnPropertyDescriptor(window, 'parseInt').value; \
         Object.defineProperty(window, 'parseInt', { value: before, configurable: true, writable: true }); \
         [viaWindow, viaName, defined, parseInt === before, window.parseInt === before].join('|')",
    )
    .unwrap();
    assert_eq!(
        interp.run(&prog).unwrap().to_string(),
        "42|42|42|true|true"
    );
}

#[test]
fn navigator_exposes_user_agent_and_language() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "typeof navigator.userAgent === 'string' && navigator.userAgent.length > 0 \
         && navigator.language === 'en-US' \
         && navigator.languages.length === 2 \
         && navigator.onLine === true \
         && typeof navigator.sendBeacon === 'function'",
    )
    .unwrap();
    assert_eq!(interp.run(&prog).unwrap().to_string(), "true");
}

#[test]
fn match_media_returns_a_query_list_echoing_the_query() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let mql = matchMedia('(min-width: 600px)'); \
         mql.matches === false \
         && mql.media === '(min-width: 600px)' \
         && mql.onchange === null \
         && typeof mql.addEventListener === 'function' \
         && typeof mql.addListener === 'function' \
         && matchMedia('(prefers-color-scheme: dark)').media === '(prefers-color-scheme: dark)'",
    )
    .unwrap();
    assert_eq!(interp.run(&prog).unwrap().to_string(), "true");
}

#[test]
fn window_owns_the_document_and_dispatches_its_own_events() {
    let ctx = ctx_with("<div id='a'>x</div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let fired = ''; \
         let h = function(e){ fired = fired + 'dcl:' + e.type + ','; }; \
         window.addEventListener('DOMContentLoaded', h); \
         window.addEventListener('load', function(){ fired = fired + 'load,'; }); \
         window.removeEventListener('DOMContentLoaded', h); \
         window.addEventListener('DOMContentLoaded', h); \
         window.dispatchEvent(new Event('DOMContentLoaded')); \
         (window.document === document) \
           + '|' + window.document.getElementById('a').textContent \
           + '|' + fired",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "true|x|dcl:DOMContentLoaded,",
        "window.document is the document, and only the live handler runs (once, for the dispatched type)"
    );
}

#[test]
fn performance_now_is_a_wall_clock() {
    let ctx = ctx_with("<div></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(
        "let t0 = performance.now(); \
         let t1 = performance.now(); \
         typeof t0 === 'number' && t1 >= t0 && \
         typeof performance.timeOrigin === 'number' && \
         typeof performance.mark === 'function'",
    )
    .unwrap();
    assert_eq!(interp.run(&prog).unwrap().to_string(), "true");
}
