//! The shell's tabs use one worker host registry, so a worker outlives the tab
//! (ADR 0058, D2).
//!
//! Everything here goes through the C ABI the Swift shell calls: one engine, two
//! tabs. The first tab registers a worker while a loopback server serves the
//! registration document and the script. The tab is then closed and the server
//! stopped. The second tab loads a URL the worker answers, and the script it
//! injects proves it: with the network off, only the host the browser kept can
//! supply those bytes. A host spawned again for the second tab would find no
//! script, answer nothing, and the load would fail.

use std::ffi::CString;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use swiftforge_ffi::*;

/// Answers the page's document and script from its own code, and nothing else.
const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var url = event.request.url;\n\
                       if (url.indexOf('/app/page.html') !== -1) {\n\
                         event.respondWith(new Response(\n\
                           \"<html><body><div style='height:40px'></div>\" +\n\
                           \"<script src='/app/extra.js'></script></body></html>\",\n\
                           { status: 200, headers: { 'content-type': 'text/html' } }));\n\
                       } else if (url.indexOf('/app/extra.js') !== -1) {\n\
                         event.respondWith(new Response('globalThis.fromWorker = 42;',\n\
                           { status: 200, headers: { 'content-type': 'text/javascript' } }));\n\
                       }\n\
                     });";

/// A document that registers the worker. The browser hands it these bytes.
const REGISTER_PAGE: &str = "<html><body><div style='height:40px'></div>\
<script>navigator.serviceWorker.register('/sw.js');</script></body></html>";

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn last_err() -> String {
    let ptr = sf_engine_last_error();
    if ptr.is_null() {
        return "<none>".into();
    }
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// A binary beside this test in `target/<profile>`: a workspace run builds it.
fn binary(name: &str) -> String {
    let exe = std::env::current_exe().expect("the test binary's path");
    let path = exe
        .parent()
        .and_then(|deps| deps.parent())
        .map(|dir| dir.join(name))
        .expect("a target directory");
    assert!(
        path.exists(),
        "{} is missing; run `cargo build --workspace` first",
        path.display()
    );
    path.to_string_lossy().into_owned()
}

fn eval_string(page: *mut SFPage, src: &str) -> String {
    let src = cstr(src);
    let ptr = sf_page_eval_string(page, src.as_ptr());
    if ptr.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_worker_answers_a_later_tab_after_the_tab_that_used_it_closed() {
    std::env::set_var("SF_RENDERER_BIN", binary("swiftforge-renderer"));
    std::env::set_var("SF_WORKER_HOST_BIN", binary("swiftforge-worker-host"));

    let mut server = Server::start();
    let register_url = server.url("/register.html");
    let page_url = server.url("/app/page.html");
    let script_url = server.url("/sw.js");

    let user_agent = cstr("worker-host-test");
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");

    // Tab 1: the worker registers. Nothing controls this document yet.
    let first = sf_page_create(engine);
    assert!(!first.is_null(), "tab 1 failed: {}", last_err());
    let url = cstr(&register_url);
    let status = sf_page_load_url(engine, first, url.as_ptr());
    assert_eq!(status.code, 0, "tab 1 load failed: {}", last_err());

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut controller = String::new();
    while Instant::now() < deadline {
        controller = eval_string(
            first,
            "navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled'",
        );
        if controller == script_url {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(controller, script_url, "the worker must register and activate");

    // The first controlled load starts the origin's host: the browser fetches
    // the script for it while the network is up, and the worker answers.
    let url = cstr(&page_url);
    let status = sf_page_load_url(engine, first, url.as_ptr());
    assert_eq!(status.code, 0, "tab 1 controlled load failed: {}", last_err());
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = String::new();
    while Instant::now() < deadline {
        seen = eval_string(first, "String(globalThis.fromWorker)");
        if seen == "42" {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(seen, "42", "the host must answer tab 1: {}", last_err());

    // Close the tab that registered the worker, then stop the network: only a
    // process the browser kept can still answer.
    assert_eq!(sf_page_destroy(engine, first).code, 0, "close tab 1");
    server.stop();

    // Tab 2: the browser's registry still has the origin's host.
    let second = sf_page_create(engine);
    assert!(!second.is_null(), "tab 2 failed: {}", last_err());
    let url = cstr(&page_url);
    let status = sf_page_load_url(engine, second, url.as_ptr());
    assert_eq!(status.code, 0, "tab 2 load failed: {}", last_err());

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = String::new();
    while Instant::now() < deadline {
        seen = eval_string(second, "String(globalThis.fromWorker)");
        if seen == "42" {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        seen, "42",
        "the worker must answer a later tab with the network off: {}",
        last_err()
    );

    // One worker, one realm: the browser fetched the script once for its host,
    // and the renderer started none of its own.
    assert_eq!(
        server.hits("/sw.js"),
        1,
        "the worker's script must be loaded once, not once per realm"
    );

    sf_page_destroy(engine, second);
    sf_engine_destroy(engine);
}

/// A loopback HTTP server for one test: the registration document, the worker
/// script, and nothing else. Its counts show what reached the network.
struct Server {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let counted = hits.clone();
        let handle = std::thread::spawn(move || {
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        let _ = socket.set_nonblocking(false);
                        let head = read_head(&mut socket);
                        let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                        *counted
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .entry(path.clone())
                            .or_insert(0) += 1;
                        let body: Option<&str> = match path.as_str() {
                            "/register.html" => Some(REGISTER_PAGE),
                            "/sw.js" => Some(SCRIPT),
                            _ => None,
                        };
                        match body {
                            Some(body) => {
                                let content_type = if path.ends_with(".js") {
                                    "text/javascript"
                                } else {
                                    "text/html"
                                };
                                let answer = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n\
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
        Server {
            base: format!("http://{address}"),
            stop,
            handle: Some(handle),
            hits,
        }
    }

    /// How many requests the server answered for `path`.
    fn hits(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .copied()
            .unwrap_or(0)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Server {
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
