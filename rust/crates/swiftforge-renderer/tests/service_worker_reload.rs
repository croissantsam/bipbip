//! A reload with no network: `RemotePage::load_url` asks the tab's service
//! worker for the document before the network, and the worker answers
//! (ADR 0058, D6).
//!
//! The page registers a worker while a loopback server serves its script. The
//! server is then stopped, so the network cannot answer anything. The reload
//! must still show the worker's document, which proves the browser took the
//! worker's answer and never called the network.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_browser::ServiceWorkerStore;
use swiftforge_ffi::RemotePage;

/// The worker answers its own document, and every other URL for a page fetch.
const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var document = event.request.url.indexOf('/app/page.html') !== -1;\n\
                       event.respondWith(new Response(\n\
                         document ? '<html><body>offline copy</body></html>' : 'from the worker',\n\
                         { status: 200, headers: { 'content-type': 'text/html' } }));\n\
                     });";

/// Registers the worker. The browser hands these bytes to the renderer.
const REGISTER_PAGE: &[u8] = b"<html><body><div style='height:40px'></div><script>\
navigator.serviceWorker.register('/sw.js');\
</script></body></html>";

fn server(script: &'static str) -> Scripts {
    Scripts::start(script)
}

#[test]
fn a_reload_is_answered_by_the_worker_with_the_network_off() {
    std::env::set_var("SF_RENDERER_BIN", env!("CARGO_BIN_EXE_swiftforge-renderer"));
    let mut scripts = server(SCRIPT);
    let page_url = scripts.url("/app/page.html");
    let script_url = scripts.url("/sw.js");

    let store = ServiceWorkerStore::new();
    let mut page =
        RemotePage::spawn_with_service_workers(200, 150, store).expect("the renderer page");
    page.load(&page_url, REGISTER_PAGE)
        .expect("load the registering page");

    // The registration activates as the document's next task, and the worker
    // then loads its script through the browser (the renderer has no socket).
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
        "the page must be controlled before the reload"
    );

    // No network at all from here on: the document can only come from the
    // worker. A network load would fail, because the server is gone.
    scripts.stop();
    page.load_url(&page_url)
        .expect("a reload the worker answers must load with no network");

    let body = page
        .eval_string("document.body.textContent")
        .expect("read the reloaded document");
    assert_eq!(
        body, "offline copy",
        "the reload must show the worker's document, not a network error page"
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
    hits: Arc<std::sync::atomic::AtomicUsize>,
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
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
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
