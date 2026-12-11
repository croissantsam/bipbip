//! The service worker's script runs, and `respondWith` answers a fetch.
//!
//! Why this exists: a registration used to install and activate with no worker
//! global scope, so nothing could answer a request and a page had no offline
//! path (ADR 0058, D1/D2/D6). These tests drive the page the way an app does —
//! `register`, then `fetch` — and the scripts are served by a real loopback
//! server, because the worker fetches its script on its own thread with the
//! engine's transport. The server is stopped before the request, so an answer
//! can only come from the worker.

use std::cell::RefCell;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::service_worker::ServiceWorkerStore;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(page_url: &str) -> (WebContext, Interpreter<'static>) {
    setup_with(&ServiceWorkerStore::new(), page_url)
}

/// A document inside a browser that owns `store`: two documents of one browser
/// share one registry, as a reload does.
fn setup_with(
    store: &std::sync::Arc<ServiceWorkerStore>,
    page_url: &str,
) -> (WebContext, Interpreter<'static>) {
    let dom = Rc::new(RefCell::new(parse("<div id='out'></div>")));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(page_url.into());
    ctx.set_service_worker_store(store.clone());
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

/// Register `script`, let the activation task start the worker, and answer once
/// the page sees `navigator.serviceWorker.controller`.
fn register(ctx: &WebContext, interp: &mut Interpreter<'static>, script: &str) {
    run(ctx, interp, &format!("navigator.serviceWorker.register('{script}');"));
    // The activation is the next task: running an empty program fires it.
    run(ctx, interp, "");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        run(ctx, interp, "");
        if eval(ctx, interp, "navigator.serviceWorker.controller ? 'yes' : 'no'") == "yes" {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the registration never activated");
}

/// Fetch `url` from page script and answer the body it read, or the rejection.
fn page_fetch(ctx: &WebContext, interp: &mut Interpreter<'static>, url: &str) -> String {
    run(
        ctx,
        interp,
        &format!(
            "globalThis.__body = 'pending';\n\
             fetch('{url}').then(function (r) {{ return r.text(); }})\n\
               .then(function (t) {{ globalThis.__body = t; }},\n\
                     function (e) {{ globalThis.__body = 'rejected: ' + e; }});"
        ),
    );
    eval(ctx, interp, "globalThis.__body")
}

/// A worker whose `fetch` handler answers every request, whatever the network
/// says: with the server stopped, the answer can only be `respondWith`'s.
#[test]
fn a_worker_script_runs_and_answers_the_fetch_with_respond_with() {
    let mut scripts = Scripts::start(vec![(
        "/sw.js",
        "self.addEventListener('fetch', function (event) {\n\
           event.respondWith(new Response('from the worker', { status: 200 }));\n\
         });",
    )]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");
    // The first request waits for the worker's install and its script load, so
    // it doubles as the readiness point.
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "from the worker",
        "the worker's `respondWith` must answer the page's request: console = {:?}",
        ctx.state.console.borrow()
    );
    // No network from here on: the second answer can only come from the worker.
    scripts.stop();
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "from the worker",
        "with the network off, the worker must still answer: console = {:?}",
        ctx.state.console.borrow()
    );
    assert_eq!(
        scripts.hits(),
        1,
        "only the worker script ever reached the server"
    );
}

/// A PWA's shape: `install` fills Cache Storage, `fetch` answers from it. With
/// the server stopped, the cached body is all the page can get.
#[test]
fn a_cached_response_answers_the_fetch_with_the_network_off() {
    let mut scripts = Scripts::start(vec![(
        "/sw.js",
        "var CACHE = 'v1';\n\
         self.addEventListener('install', function (event) {\n\
           event.waitUntil(caches.open(CACHE).then(function (cache) {\n\
             return cache.put('/app/data.txt', new Response('cached at install'));\n\
           }));\n\
         });\n\
         self.addEventListener('fetch', function (event) {\n\
           event.respondWith(caches.match(event.request).then(function (cached) {\n\
             return cached || new Response('miss', { status: 404 });\n\
           }));\n\
         });",
    )]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "cached at install",
        "the worker's cache must answer the first request: console = {:?}",
        ctx.state.console.borrow()
    );
    scripts.stop();
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "cached at install",
        "the worker's cache must answer with the network off: console = {:?}",
        ctx.state.console.borrow()
    );
    assert_eq!(
        scripts.hits(),
        1,
        "only the worker script ever reached the server"
    );
}

/// A worker that never calls `respondWith` is not an answer: the request still
/// reaches the network, so a registration does not break a page that only
/// listens for events it does not answer.
#[test]
fn a_worker_that_does_not_answer_leaves_the_request_to_the_network() {
    let scripts = Scripts::start(vec![
        (
            "/sw.js",
            "self.addEventListener('fetch', function () { var seen = 1; });",
        ),
        ("/app/data.txt", "from the network"),
    ]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");

    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "from the network",
        "a declined fetch event must leave the request to the network: console = {:?}",
        ctx.state.console.borrow()
    );
    assert_eq!(
        scripts.hits(),
        2,
        "the script and the request each reached the server exactly once"
    );
}

/// The worker belongs to the process, not to the document that registered it:
/// a later document of the same origin — the reload — does not register, and
/// its `fetch` is still answered by the same worker, with the network off.
#[test]
fn a_worker_outlives_the_document_that_registered_it() {
    let mut scripts = Scripts::start(vec![(
        "/sw.js",
        "self.addEventListener('fetch', function (event) {\n\
           event.respondWith(new Response('from the worker', { status: 200 }));\n\
         });",
    )]);
    let store = ServiceWorkerStore::new();

    let (first, mut interp) = setup_with(&store, &scripts.url("/app/page.html"));
    register(&first, &mut interp, "/sw.js");
    assert_eq!(
        page_fetch(&first, &mut interp, "/app/data.txt"),
        "from the worker",
        "the first document is answered by its worker: console = {:?}",
        first.state.console.borrow()
    );
    // The document goes away. The next one is the reload: it does not
    // register, and the registration is the browser's.
    drop(interp);
    drop(first);

    let (later, mut interp) = setup_with(&store, &scripts.url("/app/page.html"));
    run(
        &later,
        &mut interp,
        "globalThis.__controller = navigator.serviceWorker.controller\n\
           ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled';",
    );
    assert_eq!(
        eval(&later, &mut interp, "globalThis.__controller"),
        scripts.url("/sw.js"),
        "the later document is controlled by the registration it did not make"
    );

    scripts.stop();
    assert_eq!(
        page_fetch(&later, &mut interp, "/app/data.txt"),
        "from the worker",
        "with the network off, the worker still answers after the navigation: console = {:?}",
        later.state.console.borrow()
    );
}

/// A loopback HTTP server that serves the scripts of one test.
/// The page writes a cache entry and the worker reads it, on another thread: one
/// Cache Storage per process, so a page can pre-cache its shell and its worker
/// can answer from it.
#[test]
fn the_page_and_the_worker_share_one_cache() {
    let scripts = Scripts::start(vec![(
        "/sw.js",
        "self.addEventListener('fetch', function (event) {\n\
           event.respondWith(caches.match('/shared.txt').then(function (hit) {\n\
             return hit || new Response('miss');\n\
           }));\n\
         });",
    )]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");
    // The page's own thread writes; `put` settles before this program ends.
    run(
        &ctx,
        &mut interp,
        "caches.open('v1').then(function (c) {\n\
           return c.put('/shared.txt', new Response('from the page'));\n\
         });",
    );
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "from the page",
        "the worker must read the entry the page wrote: console = {:?}",
        ctx.state.console.borrow()
    );
}

/// The page posts to its controller, the worker answers through `clients`, and
/// the page hears it as a `message` event: the two realms talk, each on its own
/// thread.
#[test]
fn the_page_and_the_worker_swap_messages() {
    let scripts = Scripts::start(vec![(
        "/sw.js",
        "self.addEventListener('message', function (event) {\n\
           self.clients.matchAll().then(function (all) {\n\
             all[0].postMessage('pong:' + event.data);\n\
           });\n\
         });",
    )]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");
    run(
        &ctx,
        &mut interp,
        "globalThis.__msg = 'none';\n\
         navigator.serviceWorker.addEventListener('message', function (e) {\n\
           globalThis.__msg = e.data;\n\
         });\n\
         navigator.serviceWorker.controller.postMessage('ping');",
    );
    // The worker answers on its thread; the page hears it at its next task.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut heard = String::new();
    while Instant::now() < deadline {
        run(&ctx, &mut interp, "");
        heard = eval(&ctx, &mut interp, "globalThis.__msg");
        if heard != "none" {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        heard, "pong:ping",
        "a page's postMessage must reach the worker, and its answer the page: console = {:?}",
        ctx.state.console.borrow()
    );
}

/// A worker whose script imports another: the imported globals are the worker's,
/// so `install` and `fetch` can call them.
#[test]
fn an_imported_script_runs_in_the_worker_scope() {
    let mut scripts = Scripts::start(vec![
        ("/helper.js", "function twice(n) { return n * 2; }"),
        (
            "/sw.js",
            "importScripts('/helper.js');\n\
             self.addEventListener('fetch', function (event) {\n\
               event.respondWith(new Response(String(twice(21))));\n\
             });",
        ),
    ]);
    let (ctx, mut interp) = setup(&scripts.url("/app/page.html"));

    register(&ctx, &mut interp, "/sw.js");
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "42",
        "the imported `twice` must be visible to the worker's script: console = {:?}",
        ctx.state.console.borrow()
    );
    // The import happened while the script loaded; the answer needs no network.
    scripts.stop();
    assert_eq!(
        page_fetch(&ctx, &mut interp, "/app/data.txt"),
        "42",
        "the imported script must stay loaded with the network off: console = {:?}",
        ctx.state.console.borrow()
    );
    assert_eq!(
        scripts.hits(),
        2,
        "the worker script and its one import reached the server"
    );
}

struct Scripts {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    hits: Arc<AtomicUsize>,
}

impl Scripts {
    fn start(routes: Vec<(&str, &str)>) -> Scripts {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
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
                        let path = head
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .to_string();
                        match routes.iter().find(|(route, _)| *route == path) {
                            Some((_, body)) => {
                                let answer = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\n\
                                     Content-Length: {}\r\nConnection: close\r\n\r\n{}",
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
        }
    }

    /// How many connections this server accepted.
    fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Stop accepting connections; a request after this has no server.
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Scripts {
    fn drop(&mut self) {
        self.stop();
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
