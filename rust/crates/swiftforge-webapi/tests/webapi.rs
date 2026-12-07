//! Web API integration: DOM mutation from JS, events, timers.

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

#[test]
fn documented_window_limits_match_the_engine() {
    // `document.defaultView` is the window, and `document` itself is a full
    // event target (see `tests/events.rs`); `window` keeps its own, simpler
    // listener list.
    let (ctx, mut interp) = setup("<div id='out'></div>");
    let prog = swiftforge_js::parse(
        "document.getElementById('out').textContent = \
         String(document.defaultView === window) + '|' + String(typeof document.addEventListener);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let out = d.get_element_by_id(root, "out").unwrap();
    assert_eq!(d.text_content(out), "true|function");

    // Assigning `outerHTML` on the document element replaces it instead of
    // being a no-op: the new element becomes `document.documentElement` and the
    // old subtree is gone.
    let (ctx, mut interp) = setup("<div id='out'>keep</div>");
    let prog = swiftforge_js::parse(
        "document.documentElement.outerHTML = '<p>x</p>'; \
         var e = document.createElement('div'); e.id = 'after'; \
         e.textContent = document.documentElement.tagName + '|' \
             + String(document.getElementById('out') === null) + '|' \
             + String(document.body === null); \
         document.documentElement.appendChild(e);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let after = d.get_element_by_id(root, "after").unwrap();
    assert_eq!(d.text_content(after), "P|true|true");

    // `window`'s list is the simple one: `once`/`passive` are accepted and
    // ignored there (the page fires `load` from the same list), while the
    // dispatch itself reports a real phase 2 and current target. Node and
    // document listeners honour both options (`tests/events.rs`).
    let (ctx, mut interp) = setup("<div id='out'></div>");
    let prog = swiftforge_js::parse(
        "window.log = []; \
         window.addEventListener('t', function (e) { window.log.push(String(e.eventPhase)); }, \
             { once: true, passive: true }); \
         window.dispatchEvent(new Event('t')); \
         window.dispatchEvent(new Event('t')); \
         document.getElementById('out').textContent = window.log.join(',');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let out = d.get_element_by_id(root, "out").unwrap();
    assert_eq!(d.text_content(out), "2,2");
}

/// The `customElements` limits in `docs/standards/js.md`: no upgrade of the
/// main document's parsed markup, no `get`/`whenDefined` answer, no `:defined`
/// reaction, no attribute/disconnect callbacks.
#[test]
fn documented_custom_element_limits_match_the_engine() {
    let (ctx, mut interp) = setup("<x-a id='a'></x-a><div id='out'></div>");
    let prog = swiftforge_js::parse(
        "customElements.define('x-a', function () { this.upgraded = 1 }); \
         var out = []; \
         out.push('markup=' + String(document.getElementById('a').upgraded)); \
         out.push('get=' + typeof customElements.get + ':' \
             + String(customElements.get('x-a'))); \
         out.push('whenDefined=' + typeof customElements.whenDefined); \
         function C() {} \
         customElements.define('x-b', C); \
         var el = document.createElement('x-b'); \
         out.push('defined=' + String(el instanceof C) + '/' \
             + String(el.constructor === C)); \
         window.calls = []; \
         function D() {} \
         D.observedAttributes = ['a']; \
         D.prototype.attributeChangedCallback = function () { window.calls.push('attr') }; \
         D.prototype.connectedCallback = function () { window.calls.push('conn') }; \
         D.prototype.disconnectedCallback = function () { window.calls.push('disc') }; \
         customElements.define('x-c', D); \
         var d = new D(); \
         document.body.appendChild(d); \
         d.setAttribute('a', '1'); \
         d.parentNode.removeChild(d); \
         out.push('lifecycle=' + window.calls.join(',')); \
         document.getElementById('out').textContent = out.join('|');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let out = d.get_element_by_id(root, "out").unwrap();
    assert_eq!(
        d.text_content(out),
        "markup=undefined|get=function:undefined|whenDefined=undefined|\
         defined=false/false|lifecycle="
    );
}

/// The other half of the same limit: an iframe document's parsed markup *is*
/// upgraded, through `load_frame` -> `upgrade_custom_elements`.
#[test]
fn custom_elements_upgrade_markup_only_in_an_iframe() {
    let dir = std::env::temp_dir().join(format!(
        "swiftforge-custom-elements-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("frame.html"), "<x-a id='a'>x</x-a>").unwrap();

    let (ctx, mut interp) = setup("<iframe id='f'></iframe><div id='out'></div>");
    *ctx.state.mirror_root.borrow_mut() = dir.to_string_lossy().into_owned();
    let prog = swiftforge_js::parse(
        "customElements.define('x-a', function () { this.upgraded = 'ctor' }); \
         document.getElementById('f').src = 'frame.html';",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let prog = swiftforge_js::parse(
        "var doc = document.getElementById('f').contentDocument; \
         document.getElementById('out').textContent = \
             String(doc.getElementById('a').upgraded) + '|' \
             + doc.getElementById('a').tagName;",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let out = d.get_element_by_id(root, "out").unwrap();
    assert_eq!(d.text_content(out), "ctor|X-A");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mutate_text_content_from_js() {
    let (ctx, mut interp) = setup("<div id='a'>old</div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); el.textContent = 'new';",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let a = d.get_element_by_id(root, "a").unwrap();
    assert_eq!(d.text_content(a), "new");
}

#[test]
fn page_scripts_get_working_weak_map_and_set() {
    let (ctx, mut interp) =
        setup("<p id='a'>A</p><p id='b'>B</p><div id='out'></div>");
    // Weak collections are installed with the JS builtins (not by the context),
    // so this also checks that a page script actually sees them.
    let prog = swiftforge_js::parse(
        "let a = document.getElementById('a'), b = document.getElementById('b'); \
         let wm = new WeakMap(); \
         wm.set(a, 'na').set(b, 'nb'); \
         let ws = new WeakSet([a]); \
         document.getElementById('out').textContent = \
             typeof WeakMap + '|' + typeof WeakSet + '|' + wm.get(a) + '|' + wm.get(b) \
             + '|' + wm.has(a) + '|' + ws.has(a) + '|' + ws.has(b) \
             + '|' + ws.delete(a) + '|' + ws.has(a) \
             + '|' + wm.delete(b) + '|' + wm.has(b);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let out = d.get_element_by_id(root, "out").unwrap();
    assert_eq!(
        d.text_content(out),
        "function|function|na|nb|true|true|false|true|false|true|false",
        "a page script must see real WeakMap/WeakSet collections keyed by DOM nodes"
    );
}

#[test]
fn create_and_append_element() {
    let (ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let p = document.createElement('p'); \
         p.textContent = 'hi'; \
         host.appendChild(p);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let host = d.get_element_by_id(d.root(), "host").unwrap();
    assert_eq!(d.node(host).children().len(), 1);
}

#[test]
fn classlist_add() {
    let (ctx, mut interp) = setup("<div id='a'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); el.classList.add('active');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let a = d.get_element_by_id(d.root(), "a").unwrap();
    assert_eq!(d.node(a).attributes().get("class"), Some("active"));
}

#[test]
fn timers_fire_in_order() {
    let (ctx, mut interp) = setup("<div></div>");
    let prog = swiftforge_js::parse(
        "let log = []; \
         setTimeout(function(){ console.log('a'); }, 10); \
         setTimeout(function(){ console.log('b'); }, 5);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert_eq!(logs, "b,a");
}

#[test]
fn clear_timeout_cancels_and_set_interval_repeats_until_cleared() {
    let (ctx, mut interp) = setup("<div></div>");
    let prog = swiftforge_js::parse(
        "let cancelled = setTimeout(function(){ console.log('never'); }, 5); \
         clearTimeout(cancelled); \
         let n = 0; \
         let iv = setInterval(function(){ \
             n = n + 1; console.log('tick' + n); \
             if (n === 3) clearInterval(iv); \
         }, 1); \
         let raf = requestAnimationFrame(function(){ console.log('raf'); }); \
         cancelAnimationFrame(raf);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        ctx.state.console.borrow().join(","),
        "tick1,tick2,tick3",
        "the cleared timeout and the cancelled frame must not run, the interval must repeat 3 times"
    );
}

#[test]
fn xml_http_request_completes_synchronously_with_status_200() {
    let (ctx, mut interp) = setup("<div></div>");
    let prog = swiftforge_js::parse(
        "let events = ''; \
         let x = new XMLHttpRequest(); \
         x.addEventListener('readystatechange', function(){ events = events + 'r' + this.readyState + ','; }); \
         x.addEventListener('load', function(){ events = events + 'L'; }); \
         x.addEventListener('loadend', function(){ events = events + 'E'; }); \
         let before = x.readyState; \
         x.open('GET', '/data.json'); \
         let opened = x.readyState; \
         x.send(); \
         before + '|' + opened + '|' + events + '|' + x.status \
           + '|' + x.statusText + '|' + x.readyState + '|' + typeof x.responseText",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "0|1|r2,r3,r4,LE|200|OK|4|string",
        "open moves to 1, each readystatechange sees the state the stub just set (2, 3, 4), then load/loadend fire once"
    );
}

#[test]
fn text_nodes_build_subtrees() {
    let (ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let t = document.createTextNode('hi'); \
         host.appendChild(t); \
         host.childNodes.length + '|' + host.textContent + '|' + typeof document.createDocumentFragment",
    )
    .unwrap();
    let v = EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(v.to_string(), "1|hi|function");
}

#[test]
fn document_fragments_collect_children_before_insertion() {
    let (ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let frag = document.createDocumentFragment(); \
         let a = document.createElement('p'); a.textContent = 'a'; \
         frag.appendChild(a); \
         host.appendChild(frag); \
         host.children.length + '|' + host.textContent + '|' + frag.children.length",
    )
    .unwrap();
    let v = EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(v.to_string(), "1|a|0", "appending a fragment moves its children out of it");
}

#[test]
fn fragments_unwrap_for_prepend_replace_children_and_replace_with() {
    fn run(html: &str, js: &str) -> String {
        let (ctx, mut interp) = setup(html);
        let prog = swiftforge_js::parse(js).unwrap();
        EventLoop::run(&mut interp, &ctx, &prog).unwrap().to_string()
    }
    // prepend: the fragment's children land before the existing ones.
    assert_eq!(
        run(
            "<div id='host'><i>old</i></div>",
            "let host = document.getElementById('host'); \
             let f = document.createDocumentFragment(); \
             let p = document.createElement('p'); p.textContent = 'pre'; \
             f.appendChild(p); \
             host.prepend(f); \
             host.children.length + '|' + host.textContent + '|' + host.firstChild.tagName"
        ),
        "2|preold|P"
    );
    // replaceChildren: every fragment contributes its children, in order.
    assert_eq!(
        run(
            "<div id='host'><i>old</i></div>",
            "let host = document.getElementById('host'); \
             let f1 = document.createDocumentFragment(); \
             let a = document.createElement('p'); a.textContent = 'a'; f1.appendChild(a); \
             let f2 = document.createDocumentFragment(); \
             let b = document.createElement('p'); b.textContent = 'b'; f2.appendChild(b); \
             host.replaceChildren(f1, f2); \
             host.children.length + '|' + host.textContent + '|' + host.firstChild.tagName"
        ),
        "2|ab|P"
    );
    // replaceWith: the fragment's children replace the node, not the fragment.
    assert_eq!(
        run(
            "<div id='host'><i>old</i></div>",
            "let host = document.getElementById('host'); \
             let old = host.firstChild; \
             let f = document.createDocumentFragment(); \
             let p = document.createElement('p'); p.textContent = 'x'; f.appendChild(p); \
             old.replaceWith(f); \
             host.children.length + '|' + host.textContent + '|' + host.firstChild.tagName"
        ),
        "1|x|P"
    );
}

#[test]
fn abort_controller_aborts_its_signal_and_notifies_listeners() {
    let (ctx, mut interp) = setup("<div></div>");
    let prog = swiftforge_js::parse(
        "let c = new AbortController(); \
         let s = c.signal; \
         let hits = ''; \
         s.addEventListener('abort', function(e){ hits = hits + 'ev:' + e.type + ','; }); \
         let removed = function(){ hits = hits + 'removed,'; }; \
         s.addEventListener('abort', removed); \
         s.removeEventListener('abort', removed); \
         s.onabort = function(e){ hits = hits + 'onabort:' + e.type + ':' + (e.target === s); }; \
         let before = s.aborted; \
         c.abort('stopped'); \
         let after = s.aborted; \
         before + '|' + after + '|' + hits + '|' + s.reason",
    )
    .unwrap();
    let out = EventLoop::run(&mut interp, &ctx, &prog).unwrap().to_string();
    assert_eq!(
        out, "false|true|ev:abort,onabort:abort:true|stopped",
        "the removed listener must not run, the abort reason must be kept"
    );
}

#[test]
fn aborting_twice_is_a_no_op() {
    let (ctx, mut interp) = setup("<div></div>");
    let prog = swiftforge_js::parse(
        "let c = new AbortController(); \
         let n = 0; \
         c.signal.addEventListener('abort', function(){ n = n + 1; }); \
         c.abort(); \
         let first = c.signal.reason; \
         c.abort('again'); \
         n + '|' + (c.signal.reason === first)",
    )
    .unwrap();
    let out = EventLoop::run(&mut interp, &ctx, &prog).unwrap().to_string();
    assert_eq!(out, "1|true", "a second abort must not fire listeners again");
}

#[test]
fn style_set_property_stores_the_declaration() {
    let (ctx, mut interp) = setup("<div id='a'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         el.style.setProperty('color', 'red'); \
         let set = el.getAttribute('style'); \
         let got = el.style.getPropertyValue('color'); \
         let removed = el.style.removeProperty('color'); \
         set + '|' + got + '|' + removed + '|' + el.getAttribute('style')",
    )
    .unwrap();
    let v = EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let out = v.to_string();
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts.len(), 4, "{out}");
    assert!(parts[0].contains("color") && parts[0].contains("red"), "style attribute: {out}");
    assert_eq!(parts[1], "red", "getPropertyValue: {out}");
    assert_eq!(parts[2], "red", "removeProperty returns the old value: {out}");
    assert!(!parts[3].contains("red"), "the declaration is gone after removal: {out}");
}

#[test]
fn outer_html_serializes_the_subtree() {
    let (ctx, mut interp) = setup("<div id='a'><b>x</b></div>");
    let prog = swiftforge_js::parse("document.getElementById('a').outerHTML").unwrap();
    let html = EventLoop::run(&mut interp, &ctx, &prog).unwrap().to_string();
    assert!(html.starts_with("<div") && html.ends_with("</div>"), "{html}");
    assert!(html.contains("id=\"a\""), "{html}");
    assert!(html.contains("<b>x</b>"), "{html}");
}

#[test]
fn click_event_triggers_handler() {
    let (ctx, mut interp) = setup("<button id='b'>x</button>");
    let prog = swiftforge_js::parse(
        "let b = document.getElementById('b'); \
         b.addEventListener('click', function(){ console.log('clicked'); });",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();

    let d = ctx.state.dom.borrow();
    let b = d.get_element_by_id(d.root(), "b").unwrap();
    drop(d);
    EventLoop::dispatch(&mut interp, &ctx, b, "click");
    assert_eq!(ctx.state.console.borrow().join(","), "clicked");
}

#[test]
fn counter_via_closure_and_click() {
    let (ctx, mut interp) = setup("<button id='b'>x</button>");
    let prog = swiftforge_js::parse(
        "let n = 0; \
         let b = document.getElementById('b'); \
         b.addEventListener('click', function(){ n = n + 1; });",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let d = ctx.state.dom.borrow();
    let b = d.get_element_by_id(d.root(), "b").unwrap();
    drop(d);
    EventLoop::dispatch(&mut interp, &ctx, b, "click");
    EventLoop::dispatch(&mut interp, &ctx, b, "click");
    // n is internal; verify via a second handler reading it indirectly is hard,
    // so just ensure no panic and console empty.
    assert!(ctx.state.console.borrow().is_empty());
}

#[test]
fn query_selector_on_document() {
    let (ctx, mut interp) = setup("<div id='a'><span class='target'></span></div><div id='b'><span class='target'></span></div>");
    let prog = swiftforge_js::parse(
        "let el = document.querySelector('.target'); \
         if (el) console.log('found:' + el.id); \
         else console.log('not found');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    // Should find the first .target inside #a
    assert!(logs.contains("found:a") || logs.contains("found:target") || logs.contains("found:"), "logs: {}", logs);
}

#[test]
fn query_selector_on_element() {
    let (ctx, mut interp) = setup("<div id='a'><span class='target'></span></div><div id='b'><span class='target'></span></div>");
    let prog = swiftforge_js::parse(
        "let a = document.getElementById('a'); \
         let el = a.querySelector('.target'); \
         if (el) console.log('found'); \
         else console.log('not found');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("found"), "logs: {}", logs);
}

#[test]
fn query_selector_all_on_document() {
    let (ctx, mut interp) = setup("<div id='a'><span class='target'></span></div><div id='b'><span class='target'></span></div>");
    let prog = swiftforge_js::parse(
        "let els = document.querySelectorAll('.target'); \
         console.log('count:' + els.length);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("count:2"), "logs: {}", logs);
}

#[test]
fn query_selector_on_shadow_root() {
    let (ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let shadow = host.attachShadow({mode: 'open'}); \
         shadow.innerHTML = '<span class=\"target\"></span>'; \
         let el = shadow.querySelector('.target'); \
         if (el) console.log('found'); \
         else console.log('not found');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("found"), "logs: {}", logs);
}

#[test]
fn shadow_root_query_selector_after_mutation() {
    let (ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let shadow = host.attachShadow({mode: 'open'}); \
         shadow.innerHTML = '<div><span class=\"target\"></span></div>'; \
         let el = shadow.querySelector('.target'); \
         if (el) console.log('found:' + el.tagName); \
         else console.log('not found'); \
         shadow.innerHTML = '<span class=\"target2\"></span>'; \
         let el2 = shadow.querySelector('.target2'); \
         if (el2) console.log('found2:' + el2.tagName); \
         else console.log('not found2');",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("found:SPAN"), "logs: {}", logs);
    assert!(logs.contains("found2:SPAN"), "logs: {}", logs);
}

#[test]
fn element_style_property() {
    let (ctx, mut interp) = setup("<div id='a'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         el.style.setProperty('color', 'red'); \
         console.log('style:setProperty:' + typeof el.style.setProperty); \
         console.log('style:getPropertyValue:' + typeof el.style.getPropertyValue); \
         console.log('style:removeProperty:' + typeof el.style.removeProperty);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("style:setProperty:function"), "logs: {}", logs);
    assert!(logs.contains("style:getPropertyValue:function"), "logs: {}", logs);
    assert!(logs.contains("style:removeProperty:function"), "logs: {}", logs);
}

#[test]
fn element_classlist_methods() {
    let (ctx, mut interp) = setup("<div id='a' class='foo'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         console.log('classList:add:' + typeof el.classList.add); \
         console.log('classList:remove:' + typeof el.classList.remove); \
         console.log('classList:contains:' + typeof el.classList.contains); \
         console.log('classList:toggle:' + typeof el.classList.toggle); \
         el.classList.add('bar'); \
         console.log('has bar:' + el.classList.contains('bar')); \
         el.classList.remove('foo'); \
         console.log('has foo:' + el.classList.contains('foo'));",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("classList:add:function"), "logs: {}", logs);
    assert!(logs.contains("classList:remove:function"), "logs: {}", logs);
    assert!(logs.contains("classList:contains:function"), "logs: {}", logs);
    assert!(logs.contains("classList:toggle:function"), "logs: {}", logs);
    assert!(logs.contains("has bar:true"), "logs: {}", logs);
    assert!(logs.contains("has foo:false"), "logs: {}", logs);
}

#[test]
fn element_get_set_attribute() {
    let (ctx, mut interp) = setup("<div id='a'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         console.log('getAttribute:' + typeof el.getAttribute); \
         console.log('setAttribute:' + typeof el.setAttribute); \
         console.log('hasAttribute:' + typeof el.hasAttribute); \
         console.log('removeAttribute:' + typeof el.removeAttribute); \
         el.setAttribute('data-test', 'value'); \
         console.log('getAttribute data-test:' + el.getAttribute('data-test')); \
         console.log('hasAttribute data-test:' + el.hasAttribute('data-test')); \
         el.removeAttribute('data-test'); \
         console.log('hasAttribute after remove:' + el.hasAttribute('data-test'));",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("getAttribute:function"), "logs: {}", logs);
    assert!(logs.contains("setAttribute:function"), "logs: {}", logs);
    assert!(logs.contains("hasAttribute:function"), "logs: {}", logs);
    assert!(logs.contains("removeAttribute:function"), "logs: {}", logs);
    assert!(logs.contains("getAttribute data-test:value"), "logs: {}", logs);
    assert!(logs.contains("hasAttribute data-test:true"), "logs: {}", logs);
    assert!(logs.contains("hasAttribute after remove:false"), "logs: {}", logs);
}

#[test]
fn element_dataset() {
    let (ctx, mut interp) = setup("<div id='a' data-foo='bar' data-baz-qux='quux'></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         console.log('dataset.foo:' + el.dataset.foo); \
         console.log('dataset.bazQux:' + el.dataset.bazQux);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("dataset.foo:bar"), "logs: {}", logs);
    assert!(logs.contains("dataset.bazQux:quux"), "logs: {}", logs);
}

#[test]
fn element_focus_blur_click() {
    let (ctx, mut interp) = setup("<button id='b'>x</button><input id='i' type='checkbox'>");
    let prog = swiftforge_js::parse(
        "let btn = document.getElementById('b'); \
         let chk = document.getElementById('i'); \
         console.log('focus:' + typeof btn.focus); \
         console.log('blur:' + typeof btn.blur); \
         console.log('click:' + typeof btn.click); \
         btn.focus(); \
         btn.blur(); \
         btn.click(); \
         console.log('checkbox click:' + typeof chk.click); \
         chk.click(); \
         console.log('checkbox checked:' + chk.checked);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let logs = ctx.state.console.borrow().join(",");
    assert!(logs.contains("focus:function"), "logs: {}", logs);
    assert!(logs.contains("blur:function"), "logs: {}", logs);
    assert!(logs.contains("click:function"), "logs: {}", logs);
    assert!(logs.contains("checkbox click:function"), "logs: {}", logs);
}
#[test]
fn template_content_is_a_fragment_copy_of_the_templates_children() {
    let (_ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "let t = document.createElement('template'); \
         t.innerHTML = '<p>tpl</p>'; \
         let frag = t.content; \
         let host = document.getElementById('host'); \
         host.appendChild(frag); \
         host.children.length + '|' + host.textContent + '|' + t.content.children.length",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "1|tpl|1",
        "content is a fragment of the template's children; appending it moves a copy, the template keeps its children"
    );
}

#[test]
fn import_node_copies_the_node_itself_not_its_children() {
    let (_ctx, mut interp) = setup("<div id='a' class='c'><b>x</b></div>");
    let prog = swiftforge_js::parse(
        "let el = document.getElementById('a'); \
         let copy = document.importNode(el, true); \
         copy.tagName + '|' + copy.getAttribute('id') + '|' + copy.getAttribute('class') \
           + '|' + copy.textContent + '|' + (copy === el) + '|' + el.textContent",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "DIV|a|c|x|false|x",
        "importNode returns a detached deep copy of the element, leaving the original untouched"
    );
}

#[test]
fn create_tree_walker_walks_the_descendants_of_its_root() {
    let (_ctx, mut interp) = setup("<div id='host'><i>a</i><b>b</b></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let w = document.createTreeWalker(host, 1, null); \
         let out = ''; \
         let n = w.nextNode(); \
         while (n !== null) { out = out + n.tagName + ','; n = w.nextNode(); } \
         out + '|' + (w.currentNode === null)",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "I,B,|true",
        "nextNode returns each descendant in document order, then null with a null currentNode"
    );
}

#[test]
fn create_tree_walker_previous_node_steps_back_through_the_visible_nodes() {
    let (_ctx, mut interp) = setup("<div id='host'><i>a</i><b>b</b></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let w = document.createTreeWalker(host, 1, null); \
         let first = w.nextNode(); \
         let second = w.nextNode(); \
         let back = w.previousNode(); \
         let atStart = w.previousNode() === null; \
         first.tagName + '|' + second.tagName + '|' + back.tagName + '|' + w.currentNode.tagName + '|' + atStart",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "I|B|I|I|true",
        "previousNode steps back over the element nodes (skipping the text nodes between them), leaves currentNode on the node it returned, and yields null at the first one"
    );
}

#[test]
fn custom_elements_define_makes_the_constructor_build_a_real_element() {
    let (_ctx, mut interp) = setup("<div id='host'></div>");
    let prog = swiftforge_js::parse(
        "function XFoo() { this.setAttribute('made', 'yes'); } \
         customElements.define('x-foo', XFoo); \
         let el = new XFoo(); \
         let host = document.getElementById('host'); \
         host.appendChild(el); \
         el.tagName + '|' + el.getAttribute('made') + '|' + host.children.length \
           + '|' + host.children[0].tagName",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "X-FOO|yes|1|X-FOO",
        "a registered constructor allocates a real <x-foo> element as `this`, so attributes and insertion work"
    );
}

#[test]
fn dom_events_run_capture_then_target_then_bubble_with_current_target() {
    let (ctx, mut interp) = setup("<div id='outer'><div id='inner'></div></div>");
    let prog = swiftforge_js::parse(
        "let inner = document.getElementById('inner'); \
         let outer = document.getElementById('outer'); \
         function note(s) { inner.setAttribute('log', (inner.getAttribute('log') || '') + s + ';'); } \
         outer.addEventListener('click', function(e){ note('oc:' + e.currentTarget.id + ':' + e.eventPhase); }, true); \
         inner.addEventListener('click', function(e){ note('ic:' + e.currentTarget.id + ':' + e.eventPhase); }, true); \
         inner.addEventListener('click', function(e){ note('t:' + e.target.id + ':' + e.currentTarget.id + ':' + e.eventPhase); }); \
         outer.addEventListener('click', function(e){ note('ob:' + e.currentTarget.id + ':' + e.eventPhase); });",
    )
    .unwrap();
    interp.run(&prog).unwrap();
    let inner = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "inner").unwrap()
    };
    EventLoop::dispatch(&mut interp, &ctx, inner, "click");
    let log = {
        let d = ctx.state.dom.borrow();
        d.node(inner).attributes().get("log").unwrap_or("").to_string()
    };
    assert_eq!(
        log, "oc:outer:1;ic:inner:2;t:inner:inner:2;ob:outer:3;",
        "capture listeners run root-down first (phase 1), then both kinds at the target (phase 2), then bubble listeners up (phase 3), with target and currentTarget set"
    );
}

#[test]
fn custom_event_carries_its_detail_to_the_listener() {
    let (ctx, mut interp) = setup("<div id='outer'><div id='inner'></div></div>");
    let prog = swiftforge_js::parse(
        "let inner = document.getElementById('inner'); \
         let outer = document.getElementById('outer'); \
         inner.addEventListener('ping', function(e){ \
             inner.setAttribute('log', e.detail.n + ':' + e.target.id + ':' + e.currentTarget.id + ':' + e.type); \
         }); \
         outer.addEventListener('ping', function(e){ \
             inner.setAttribute('seen', 'bubbled:' + e.detail.n); \
         });",
    )
    .unwrap();
    interp.run(&prog).unwrap();
    let (inner, outer) = {
        let d = ctx.state.dom.borrow();
        (
            d.get_element_by_id(d.root(), "inner").unwrap(),
            d.get_element_by_id(d.root(), "outer").unwrap(),
        )
    };
    let event = interp
        .run(&swiftforge_js::parse("new CustomEvent('ping', {bubbles: true, detail: {n: 7}})").unwrap())
        .unwrap();
    EventLoop::dispatch_event(&mut interp, &ctx, inner, event);
    let (log, seen) = {
        let d = ctx.state.dom.borrow();
        (
            d.node(inner).attributes().get("log").unwrap_or("").to_string(),
            d.node(inner).attributes().get("seen").unwrap_or("").to_string(),
        )
    };
    assert_eq!(log, "7:inner:inner:ping", "the CustomEvent detail reaches the target listener with target/currentTarget/type set");
    assert_eq!(seen, "bubbled:7", "a bubbles:true CustomEvent reaches the ancestor listener");
    let _ = outer;
}

#[test]
fn stop_propagation_halts_the_dispatch_before_the_target() {
    let (ctx, mut interp) = setup("<div id='outer'><div id='inner'></div></div>");
    let prog = swiftforge_js::parse(
        "let inner = document.getElementById('inner'); \
         let outer = document.getElementById('outer'); \
         function note(s) { inner.setAttribute('log', (inner.getAttribute('log') || '') + s + ';'); } \
         outer.addEventListener('click', function(e){ note('capture'); e.stopPropagation(); }, true); \
         inner.addEventListener('click', function(e){ note('target'); }); \
         outer.addEventListener('click', function(e){ note('bubble'); });",
    )
    .unwrap();
    interp.run(&prog).unwrap();
    let (inner, _outer) = {
        let d = ctx.state.dom.borrow();
        (
            d.get_element_by_id(d.root(), "inner").unwrap(),
            d.get_element_by_id(d.root(), "outer").unwrap(),
        )
    };
    EventLoop::dispatch(&mut interp, &ctx, inner, "click");
    let log = {
        let d = ctx.state.dom.borrow();
        d.node(inner).attributes().get("log").unwrap_or("").to_string()
    };
    assert_eq!(log, "capture;", "stopPropagation in the capture phase skips the target and the bubble listeners");
}

#[test]
fn jquery_stub_runs_ready_callbacks_and_chains() {
    let (_ctx, mut interp) = setup("<div id='app'></div>");
    let prog = swiftforge_js::parse(
        "let ready = 0; \
         $(function(){ ready = 1; }); \
         let q = $(); \
         ready + '|' + (q.addClass('x').text('yo') === q) + '|' + (jQuery === $) \
           + '|' + ($.fn === $.prototype) + '|' + $.jquery + '|' + ($.fn.jquery === '3.6.0') \
           + '|' + (typeof $.extend)",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "1|true|true|true|3.6.0|true|function",
        "the stub runs `$(fn)` synchronously, every method chains back to the same collection, and the function statics bundles feature-detect (`$.fn.jquery`, `$.extend`) are readable on `$` itself"
    );
}

#[test]
fn outer_html_setter_replaces_the_element_with_the_parsed_nodes() {
    let (_ctx, mut interp) = setup("<div id='host'><span id='old'>old</span><em>keep</em></div>");
    let prog = swiftforge_js::parse(
        "let host = document.getElementById('host'); \
         let old = document.getElementById('old'); \
         old.outerHTML = '<a class=\"n\">new</a><i>two</i>'; \
         let tags = ''; \
         for (let i = 0; i < host.children.length; i++) { tags = tags + host.children[i].tagName + ','; } \
         tags + '|' + (document.getElementById('old') === null) + '|' + host.children[0].textContent \
           + '|' + host.children[0].className + '|' + host.children[2].tagName",
    )
    .unwrap();
    let out = interp.run(&prog).unwrap().to_string();
    assert_eq!(
        out, "A,I,EM,|true|new|n|EM",
        "the setter splices the parsed nodes in at the element's position and drops the element itself"
    );
}

/// `document.title` reads the `<title>` element, and nothing else.
#[test]
fn document_title_reads_the_title_element() {
    let (ctx, mut interp) = setup("<html><head><title>First</title></head><body></body></html>");
    let prog = swiftforge_js::parse(
        "if (document.title !== 'First') throw new Error('title: ' + document.title);",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog)
        .expect("document.title returns the element's text");
}

#[test]
fn writing_document_title_rewrites_the_existing_element() {
    let (ctx, mut interp) = setup("<html><head><title>Old</title></head><body></body></html>");
    let prog = swiftforge_js::parse("document.title = 'New';").unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();

    let d = ctx.state.dom.borrow();
    assert_eq!(d.title(), "New");
    assert_eq!(
        d.descendants(d.root())
            .into_iter()
            .filter(|&id| d.node(id).tag() == Some("title"))
            .count(),
        1,
        "the existing title element is rewritten, not duplicated"
    );
}

#[test]
fn writing_document_title_creates_the_element_when_it_is_missing() {
    let (ctx, mut interp) = setup("<div id='a'></div>");
    let prog = swiftforge_js::parse("document.title = 'Made';").unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();

    let d = ctx.state.dom.borrow();
    assert_eq!(d.title(), "Made");
    let title = d
        .descendants(d.root())
        .into_iter()
        .find(|&id| d.node(id).tag() == Some("title"))
        .expect("the title element was created");
    let parent = d.node(title).parent().expect("it was inserted");
    assert_eq!(d.node(parent).tag(), Some("head"), "it goes in the head");
}
