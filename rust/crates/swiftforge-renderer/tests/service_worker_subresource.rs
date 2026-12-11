//! A controlled subresource, answered by the browser before the network: the
//! request never leaves the browser, and the worker's bytes reach the page
//! (ADR 0058, D6).
//!
//! The page registers a worker while a loopback server serves its script. The
//! server is then stopped. A second document asks for `/app/extra.js`; only the
//! worker can answer it, so the script's effect proves the path: `RequestResource`
//! → `begin_fetch` → `ServiceWorkerFetch` → the renderer's realm → the page.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_browser::ServiceWorkerStore;
use swiftforge_ffi::RemotePage;

/// Answers the page's script from its own code, and nothing else.
const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var script = event.request.url.indexOf('/app/extra.js') !== -1;\n\
                       event.respondWith(script\n\
                         ? new Response('globalThis.fromWorker = 42;',\n\
                             { status: 200, headers: { 'content-type': 'text/javascript' } })\n\
                         : new Response('not from here', { status: 404 }));\n\
                     });";

/// Registers the worker. The browser hands these bytes to the renderer.
const REGISTER_PAGE: &[u8] = b"<html><body><div style='height:40px'></div><script>\
navigator.serviceWorker.register('/sw.js');\
</script></body></html>";

/// A document that asks for one script, which only the worker can supply.
const PAGE_WITH_SCRIPT: &[u8] = b"<html><body><div style='height:40px'></div>\
<script src='/app/extra.js'></script></body></html>";

#[test]
fn a_subresource_is_answered_by_the_worker_with_the_network_off() {
    std::env::set_var("SF_RENDERER_BIN", env!("CARGO_BIN_EXE_swiftforge-renderer"));
    let mut scripts = Scripts::start(SCRIPT);
    let page_url = scripts.url("/app/page.html");
    let second_url = scripts.url("/app/other.html");
    let script_url = scripts.url("/sw.js");

    let store = ServiceWorkerStore::new();
    let mut page =
        RemotePage::spawn_with_service_workers(200, 150, store).expect("the renderer page");
    page.load(&page_url, REGISTER_PAGE)
        .expect("load the registering page");

    // The worker starts at activation and loads its script through the browser.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut state = String::new();
    while Instant::now() < deadline {
        state = page
            .eval_string(
                "navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled'",
            )
            .unwrap_or_default();
        if state == script_url {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        state, script_url,
        "the page must be controlled before the subresource is asked for"
    );

    // No network at all from here on. A subresource that reached the server
    // would fail, and the script would never run.
    scripts.stop();
    page.load(&second_url, PAGE_WITH_SCRIPT)
        .expect("load the document that asks for a controlled script");
    // A subresource answer travels through the browser and back, so the script
    // runs as the page's next task rather than inside `load`.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut ran = String::new();
    while Instant::now() < deadline {
        ran = page
            .eval_string("String(globalThis.fromWorker)")
            .expect("read what the script set");
        if ran == "42" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        ran, "42",
        "the script must run with the worker's bytes, with no network"
    );
    assert_eq!(
        scripts.hits(),
        1,
        "only the worker's script may have reached the server"
    );
}

/// A loopback HTTP server that serves the worker script of one test.
struct Scripts {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    hits: Arc<AtomicUsize>,
}

impl Scripts {
    fn start(script: &'static str) -> Scripts {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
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
                        let body: Option<&str> = if path == "/sw.js" {
                            Some(script)
                        } else {
                            None
                        };
                        match body {
                            Some(body) => {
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
