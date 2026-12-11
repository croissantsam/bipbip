//! `Worker`: a script on its own thread, and messages both ways.
//!
//! Why this exists: without a worker global, a page could not do work off its
//! own scope at all. These tests drive the API the way a page does (`new
//! Worker`, `onmessage`, `postMessage`), and pin the three properties that
//! matter: the script runs in a realm of its own, a loop in the worker does not
//! block the page, and the script's bytes are fetched on the worker's thread so
//! `new Worker` returns at once.
//!
//! The scripts are served by a real loopback HTTP server, not a mock fetcher:
//! the worker thread fetches them with the engine's own transport, and a mock
//! cannot cross a thread boundary.

use std::cell::RefCell;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(page_url: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(page_url.into());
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

/// Run the page's tasks until `check` holds or `limit` passes.
fn wait_for(
    ctx: &WebContext,
    interp: &mut Interpreter<'static>,
    check: impl Fn(&WebContext, &mut Interpreter<'static>) -> bool,
    limit: Duration,
) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        run(ctx, interp, "");
        if check(ctx, interp) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn a_worker_posts_a_message_back_to_the_page() {
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "onmessage = function (e) { postMessage('pong:' + e.data); };",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage('ping');",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "pong:ping",
            Duration::from_secs(5),
        ),
        "the worker's answer reaches the page's own message handler"
    );
}

#[test]
fn a_bigint_survives_the_clone_between_the_two_realms() {
    // A BigInt is exact, so the clone must carry the digits and not a
    // rounded number: 2^53 + 1 has no double that holds it.
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "onmessage = function (e) { postMessage(e.data + 1n); };",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = String(e.data); };\n\
         globalThis.__w.postMessage(9007199254740993n);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "9007199254740994",
            Duration::from_secs(5),
        ),
        "the worker reads the BigInt exactly and answers the next one"
    );
}

#[test]
fn the_worker_runs_in_a_scope_of_its_own() {
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "var shared = 'worker';\nonmessage = function () { postMessage(shared + ':' + typeof document); };",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "var shared = 'page';\n\
         globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage(null);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "worker:undefined",
            Duration::from_secs(5),
        ),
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
    let scripts = Scripts::start(vec![("/worker.js", "postMessage(notDefined);")], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__why = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onerror = function (e) { globalThis.__why = e.message; };",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| !eval(ctx, interp, "globalThis.__why").is_empty(),
            Duration::from_secs(5),
        ),
        "the worker's failure must reach the page"
    );
    let why = eval(&ctx, &mut interp, "globalThis.__why");
    assert!(
        why.contains("notDefined"),
        "the failure names the missing binding, got {why:?}"
    );
}

#[test]
fn a_looping_worker_does_not_block_the_page() {
    // The worker spins for most of a second on its own thread. The page must run
    // its timer before the worker finishes answering, and must keep running it
    // while the worker is still busy. A worker on the page's thread would make
    // the first timer fire only after the loop ended.
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "var until = Date.now() + 700;\n\
             while (Date.now() < until) {}\n\
             postMessage('done');",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__first_tick = 'not run';\n\
         globalThis.__ticks = 0;\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         setTimeout(function () {\n\
           globalThis.__first_tick = globalThis.__got;\n\
           globalThis.__ticks = 1;\n\
         }, 0);",
    );

    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__first_tick"),
        "",
        "the page's timer ran before the looping worker answered"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__ticks)"),
        "1",
        "the timer really ran, so the page had control"
    );

    // While the worker is still looping, the page keeps getting tasks.
    let mut extra_ticks = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(150)
        && eval(&ctx, &mut interp, "globalThis.__got").is_empty()
    {
        run(
            &ctx,
            &mut interp,
            "setTimeout(function () { globalThis.__ticks += 1; }, 0);",
        );
        extra_ticks += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        extra_ticks > 3,
        "the page must keep running tasks while the worker loops (ran {extra_ticks})"
    );

    // And the worker's answer arrives when it is done.
    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "done",
            Duration::from_secs(5),
        ),
        "the loop ends and the worker posts its message"
    );
}

#[test]
fn a_slow_worker_script_does_not_block_the_constructor() {
    // The server waits before it answers with the worker script. The page thread
    // must not: `new Worker` returns while the request is still in flight, and
    // the realm starts when the bytes arrive.
    let scripts = Scripts::start(
        vec![("/worker.js", "postMessage('ready');")],
        Duration::from_millis(400),
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    let started = Instant::now();
    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };",
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "the constructor must not wait for the script, took {elapsed:?}"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__got"),
        "",
        "nothing has run yet: the script is still loading"
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "ready",
            Duration::from_secs(5),
        ),
        "the worker starts once its script arrives"
    );
}

#[test]
fn a_worker_can_import_another_script() {
    let scripts = Scripts::start(
        vec![
            (
                "/worker.js",
                "importScripts('helper.js');\npostMessage(twice(21));",
            ),
            ("/helper.js", "function twice(n) { return n * 2; }"),
        ],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = String(e.data); };",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "42",
            Duration::from_secs(5),
        ),
        "a function imported with importScripts is visible to the worker's script"
    );
}

#[test]
fn a_timer_inside_a_worker_fires() {
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "setTimeout(function () { postMessage('late'); }, 30);",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "late",
            Duration::from_secs(5),
        ),
        "a worker's setTimeout fires on the worker's own clock"
    );
}

#[test]
fn a_worker_script_from_another_origin_is_refused() {
    let (ctx, mut interp) = setup("https://site.test/app");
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

#[test]
fn a_shared_buffer_is_shared_between_the_page_and_its_worker() {
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "onmessage = function (e) {\n\
               var v = new Int32Array(e.data);\n\
               for (var i = 0; i < 1000; i++) { Atomics.add(v, 0, 1); }\n\
               postMessage('done');\n\
             };",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));
    ctx.set_cross_origin_isolated(&mut interp, true);

    run(
        &ctx,
        &mut interp,
        "globalThis.__sab = new SharedArrayBuffer(4);\n\
         globalThis.__view = new Int32Array(globalThis.__sab);\n\
         globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function () { globalThis.__got = 'done'; };\n\
         globalThis.__w.postMessage(globalThis.__sab);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "done",
            Duration::from_secs(5),
        ),
        "the worker's answer reaches the page"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "Atomics.load(globalThis.__view, 0)"),
        "1000",
        "the page reads the worker's 1000 atomic adds: one memory, not a copy"
    );
}

#[test]
fn a_worker_fetches_a_url() {
    let scripts = Scripts::start(
        vec![
            (
                "/worker.js",
                "onmessage = function () {\n\
                   fetch('data.json').then(function (r) {\n\
                     if (!r.ok) { postMessage('not ok'); return; }\n\
                     return r.json().then(function (j) {\n\
                       postMessage(r.status + ':' + j.name);\n\
                     });\n\
                   });\n\
                 };",
            ),
            ("/data.json", "{\"name\":\"ping\"}"),
        ],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage(null);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "200:ping",
            Duration::from_secs(5),
        ),
        "the worker's fetch resolves with a response the page never waits on"
    );
}

#[test]
fn a_module_worker_imports_another_module() {
    let scripts = Scripts::start(
        vec![
            (
                "/main.js",
                "import { twice } from './helper.js';\npostMessage(twice(21));",
            ),
            ("/helper.js", "export function twice(n) { return n * 2; }"),
        ],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('main.js', { type: 'module' });\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "42",
            Duration::from_secs(5),
        ),
        "a module worker runs its script as a module and resolves its import"
    );
}

#[test]
fn a_message_handler_that_throws_does_not_stop_the_worker() {
    let scripts = Scripts::start(
        vec![(
            "/worker.js",
            "var seen = 0;\n\
             onmessage = function (e) {\n\
               seen++;\n\
               if (e.data === 'boom') { throw new Error('boom'); }\n\
               postMessage('alive:' + seen);\n\
             };",
        )],
        Duration::ZERO,
    );
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__err = '';\n\
         globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onerror = function (e) { globalThis.__err = String(e.message); };\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage('boom');\n\
         globalThis.__w.postMessage('again');",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "alive:2",
            Duration::from_secs(5),
        ),
        "the second message is handled after the first handler threw"
    );
    let err = eval(&ctx, &mut interp, "String(globalThis.__err)");
    assert!(
        err.contains("boom"),
        "the thrown handler error reaches the page, got {err}"
    );
}

#[test]
fn a_worker_fetch_follows_the_same_cors_policy_as_the_page() {
    // Two other origins: one refuses to be read, one says `*`.
    let closed = Scripts::start(
        vec![("/secret.json", "{\"name\":\"secret\"}")],
        Duration::ZERO,
    );
    let open = Scripts::cors(vec![("/open.json", "{\"name\":\"open\"}")], Duration::ZERO);
    let body = format!(
        "onmessage = function () {{\n\
           fetch('{}').then(function (r) {{ return r.text(); }})\n\
             .then(function (t) {{ postMessage('read:' + t); }})\n\
             .catch(function (e) {{ postMessage('blocked:' + e); }});\n\
           fetch('{}').then(function (r) {{ return r.text(); }})\n\
             .then(function (t) {{ postMessage('open:' + t); }})\n\
             .catch(function (e) {{ postMessage('open-blocked:' + e); }});\n\
         }};",
        closed.url("/secret.json"),
        open.url("/open.json")
    );
    let scripts = Scripts::start(vec![("/worker.js", &body)], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__msgs = [];\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__msgs.push(e.data); };\n\
         globalThis.__w.postMessage(null);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__msgs.length") == "2",
            Duration::from_secs(5),
        ),
        "both fetches settle"
    );
    let msgs = eval(&ctx, &mut interp, "globalThis.__msgs.join('|')");
    assert!(
        msgs.contains("blocked:TypeError: Failed to fetch"),
        "a cross-origin body without Access-Control-Allow-Origin is refused, got {msgs}"
    );
    assert!(
        !msgs.contains("secret"),
        "the refused body never reaches the worker, got {msgs}"
    );
    assert!(
        msgs.contains("open:{\"name\":\"open\"}"),
        "the same request with Access-Control-Allow-Origin is readable, got {msgs}"
    );
}

#[test]
fn a_worker_fetch_obeys_the_page_connect_src() {
    let probe = Scripts::cors(vec![("/probe.json", "{\"name\":\"probe\"}")], Duration::ZERO);
    let body = format!(
        "onmessage = function () {{\n\
           fetch('{}').then(function (r) {{ return r.text(); }})\n\
             .then(function (t) {{ postMessage('read:' + t); }})\n\
             .catch(function (e) {{ postMessage('blocked:' + e); }});\n\
         }};",
        probe.url("/probe.json")
    );
    let scripts = Scripts::start(vec![("/worker.js", &body)], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));
    // The page's own policy: everything off-origin is off-limits.
    ctx.state
        .connect_policy
        .borrow_mut()
        .clone_from(&swiftforge_net::csp::ConnectPolicy::parse("default-src 'self'"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage(null);",
    );

    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "String(globalThis.__got)").starts_with("blocked"),
            Duration::from_secs(5),
        ),
        "the worker's fetch is refused"
    );
    let why = eval(&ctx, &mut interp, "String(globalThis.__got)");
    assert!(
        why.contains("TypeError: Failed to fetch"),
        "the refused promise settles as a network error, got {why}"
    );
    assert_eq!(
        probe.hits(),
        0,
        "a destination the policy refuses is never contacted"
    );
}

#[test]
fn a_worker_fetch_carries_the_document_origin_and_referer() {
    // The document is served by `scripts`; the request goes to another port.
    let target = Scripts::cors(
        vec![("/data.json", "{\"name\":\"origin\"}")],
        Duration::ZERO,
    );
    let body = format!(
        "onmessage = function () {{\n\
           fetch('{}').then(function (r) {{ return r.text(); }})\n\
             .then(function () {{ postMessage('ok'); }})\n\
             .catch(function (e) {{ postMessage('failed:' + e); }});\n\
         }};",
        target.url("/data.json")
    );
    let scripts = Scripts::start(vec![("/worker.js", &body)], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__got = '';\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };\n\
         globalThis.__w.postMessage(null);",
    );
    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__got") == "ok",
            Duration::from_secs(5),
        ),
        "the worker's fetch settles"
    );

    let heads = target.heads();
    let head = heads
        .iter()
        .find(|head| head.starts_with("GET /data.json"))
        .unwrap_or_else(|| panic!("the fetch reached the server, heads: {heads:?}"));
    let head = head.to_ascii_lowercase();
    assert!(
        head.contains(&format!("\r\norigin: {}\r\n", scripts.base)),
        "the request carries the document's origin, head: {head}"
    );
    // The default policy (`strict-origin-when-cross-origin`) sends the origin
    // and not the full URL of the document.
    assert!(
        head.contains(&format!("\r\nreferer: {}\r\n", scripts.base)),
        "the request carries the document's referer, head: {head}"
    );
    assert!(
        !head.contains("/app"),
        "the referer is the origin, not the document's full URL, head: {head}"
    );
}

#[test]
fn a_cross_origin_import_script_without_cors_is_refused() {
    let closed = Scripts::start(
        vec![("/other.js", "globalThis.__imported = 'closed';")],
        Duration::ZERO,
    );
    let open = Scripts::cors(
        vec![("/other.js", "globalThis.__imported = 'open';")],
        Duration::ZERO,
    );
    let body = format!(
        "onmessage = function () {{\n\
           try {{\n\
             importScripts('{}');\n\
             postMessage('loaded:' + globalThis.__imported);\n\
           }} catch (e) {{\n\
             postMessage('blocked:' + e);\n\
           }}\n\
           importScripts('{}');\n\
           postMessage('open:' + globalThis.__imported);\n\
         }};",
        closed.url("/other.js"),
        open.url("/other.js")
    );
    let scripts = Scripts::start(vec![("/worker.js", &body)], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__msgs = [];\n\
         globalThis.__w = new Worker('worker.js');\n\
         globalThis.__w.onmessage = function (e) { globalThis.__msgs.push(e.data); };\n\
         globalThis.__w.postMessage(null);",
    );
    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| eval(ctx, interp, "globalThis.__msgs.length") == "2",
            Duration::from_secs(5),
        ),
        "both importScripts calls settle"
    );

    let msgs = eval(&ctx, &mut interp, "globalThis.__msgs.join('|')");
    assert!(
        msgs.contains("NetworkError: importScripts"),
        "a cross-origin script without Access-Control-Allow-Origin is refused, got {msgs}"
    );
    assert!(
        !msgs.contains("loaded"),
        "the refused script never runs, got {msgs}"
    );
    assert!(
        msgs.contains("open:open"),
        "the same script with Access-Control-Allow-Origin runs, got {msgs}"
    );
    assert_eq!(
        closed.hits(),
        1,
        "the refused script was requested once, then its body was refused"
    );
}

#[test]
fn a_module_import_from_another_origin_without_cors_is_refused() {
    let closed = Scripts::start(
        vec![("/other.js", "export const value = 'secret';")],
        Duration::ZERO,
    );
    let body = format!(
        "import {{ value }} from '{}';\npostMessage(value);",
        closed.url("/other.js")
    );
    let scripts = Scripts::start(vec![("/main.js", &body)], Duration::ZERO);
    let (ctx, mut interp) = setup(&scripts.url("/app"));

    run(
        &ctx,
        &mut interp,
        "globalThis.__err = '';\n\
         globalThis.__got = '';\n\
         globalThis.__w = new Worker('main.js', { type: 'module' });\n\
         globalThis.__w.onerror = function (e) { globalThis.__err = String(e.message); };\n\
         globalThis.__w.onmessage = function (e) { globalThis.__got = e.data; };",
    );
    assert!(
        wait_for(
            &ctx,
            &mut interp,
            |ctx, interp| !eval(ctx, interp, "globalThis.__err").is_empty(),
            Duration::from_secs(5),
        ),
        "the module graph fails to load and the page hears an error"
    );

    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__got"),
        "",
        "the module body never runs"
    );
    assert_eq!(
        closed.hits(),
        1,
        "the refused import is requested once, not twice: the loader asks for the same key only once"
    );
}

/// A loopback HTTP server that serves the worker scripts of one test.
struct Scripts {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// How many connections the server accepted: a refused request must never
    /// reach this count.
    hits: Arc<AtomicUsize>,
    /// The request head of every connection, in order, so a test can read the
    /// headers the engine sent.
    heads: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Scripts {
    /// Serve each `(path, body)`, answering after `delay`.
    fn start(routes: Vec<(&str, &str)>, delay: Duration) -> Scripts {
        Scripts::serve(routes, delay, false)
    }

    /// The same server, with `Access-Control-Allow-Origin: *` on every answer.
    fn cors(routes: Vec<(&str, &str)>, delay: Duration) -> Scripts {
        Scripts::serve(routes, delay, true)
    }

    /// How many connections this server has accepted.
    fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }

    /// The request head of every connection, in order.
    fn heads(&self) -> Vec<String> {
        self.heads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn serve(routes: Vec<(&str, &str)>, delay: Duration, cors: bool) -> Scripts {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = heads.clone();
        let routes: Vec<(String, String)> = routes
            .into_iter()
            .map(|(path, body)| (path.to_string(), body.to_string()))
            .collect();
        let handle = std::thread::spawn(move || {
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        counted.fetch_add(1, Ordering::Relaxed);
                        let _ = socket.set_nonblocking(false);
                        let head = read_head(&mut socket);
                        recorded
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .push(head.clone());
                        let path = head
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .to_string();
                        match routes.iter().find(|(route, _)| *route == path) {
                            Some((_, body)) => {
                                if !delay.is_zero() {
                                    std::thread::sleep(delay);
                                }
                                let cors = if cors {
                                    "Access-Control-Allow-Origin: *\r\n"
                                } else {
                                    ""
                                };
                                let answer = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\n\
                                     {cors}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = socket.write_all(answer.as_bytes());
                            }
                            None => {
                                let _ = socket.write_all(
                                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\
                                      Connection: close\r\n\r\n",
                                );
                            }
                        }
                    }
                    Err(ref error) if error.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(_) => break,
                }
            }
        });
        Scripts {
            base: format!("http://{address}"),
            stop,
            handle: Some(handle),
            hits,
            heads,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

impl Drop for Scripts {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_head(socket: &mut impl Read) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if socket.read_exact(&mut byte).is_err() {
            break;
        }
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}
