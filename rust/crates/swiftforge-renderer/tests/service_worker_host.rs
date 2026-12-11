//! The worker lives in its own process, so it outlives the tab (ADR 0058, D2).
//!
//! Tab 1 loads a document whose script comes from the worker; the browser
//! spawns the host for the origin and the worker answers. Tab 1 is then closed
//! and the server is stopped, so no script can be fetched again. Tab 2, served
//! by the same browser (same registry, same hosts), asks for the same script: it
//! must still come from the worker. A host respawn would fail, because the
//! network is down.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_browser::worker_host::WorkerHosts;
use swiftforge_browser::{RendererCommand, Session};
use swiftforge_ipc::{QueryKind, QueryValue};
use swiftforge_origin::service_worker::ServiceWorkerStore;
use swiftforge_origin::Origin;

const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var script = event.request.url.indexOf('/app/extra.js') !== -1;\n\
                       event.respondWith(new Response(\n\
                         script ? 'globalThis.fromWorker = 42;' : 'not from here',\n\
                         { status: 200, headers: { 'content-type': 'text/javascript' } }));\n\
                     });";

const PAGE: &[u8] = b"<html><body><div style='height:40px'></div>\
<script src='/app/extra.js'></script></body></html>";

/// Both binaries live beside this test in `target/<profile>`: a workspace run
/// builds them, and a targeted run needs `cargo build --workspace` first.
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

fn tab(store: &Arc<ServiceWorkerStore>, hosts: &std::rc::Rc<WorkerHosts>) -> Session {
    let program = std::env::var("SF_RENDERER_BIN")
        .expect("SF_RENDERER_BIN names the renderer binary for this test");
    let mut session = Session::spawn(RendererCommand::new(program).with_viewport(200, 150))
        .expect("spawn the renderer");
    session.set_service_worker_store(store.clone());
    session.set_worker_hosts(hosts.clone());
    session
}

/// Load the document and answer what the subresource script set, or "none".
fn script_ran(session: &mut Session, page_url: &str) -> String {
    session
        .load_with_headers(
            page_url,
            PAGE,
            vec![("content-type".to_string(), "text/html".to_string())],
        )
        .expect("load the document");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = String::new();
    while Instant::now() < deadline {
        let value = session.query(
            QueryKind::EvalString("String(globalThis.fromWorker)".into()),
            Duration::from_secs(5),
        );
        seen = match value {
            Ok(QueryValue::Text(text)) => text,
            _ => "none".to_string(),
        };
        if seen == "42" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    seen
}

#[test]
fn the_worker_answers_after_the_tab_that_used_it_is_gone() {
    std::env::set_var("SF_RENDERER_BIN", binary("swiftforge-renderer"));
    std::env::set_var("SF_WORKER_HOST_BIN", binary("swiftforge-worker-host"));
    let mut scripts = Scripts::start(SCRIPT);
    let page_url = scripts.url("/app/page.html");
    let script_url = scripts.url("/sw.js");

    let store = ServiceWorkerStore::new();
    let origin = Origin::from_page_url(&page_url);
    store
        .register(&origin, &script_url, None)
        .expect("register the worker");
    store.advance(&origin, swiftforge_origin::service_worker::WorkerState::Activated);
    // The browser owns the hosts, not a tab: one registry for every document.
    let hosts = WorkerHosts::new(store.clone()).expect("SF_WORKER_HOST_BIN names the host binary");

    {
        let mut first = tab(&store, &hosts);
        assert_eq!(
            script_ran(&mut first, &page_url),
            "42",
            "the worker must answer the tab's subresource"
        );
    }
    assert_eq!(hosts.running(), 1, "one host process serves the origin");

    // No tab is open, and the network is down: only the host can still answer.
    scripts.stop();
    let mut second = tab(&store, &hosts);
    assert_eq!(
        script_ran(&mut second, &page_url),
        "42",
        "the worker must answer a later tab with the network off"
    );
    assert_eq!(hosts.running(), 1, "the tab reuse the one host, not a new one");
    assert_eq!(scripts.hits(), 1, "only the script ever reached the server");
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
                        let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                        let body: Option<&str> = if path == "/sw.js" { Some(script) } else { None };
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

    fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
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
