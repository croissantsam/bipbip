//! The page and the worker in the host process share one Cache Storage
//! (ADR 0010, ADR 0058).
//!
//! Everything goes through the C ABI the shell calls. The first tab writes an
//! entry from its own script, then becomes controlled and loads a document the
//! worker (in its own process) answers by reading that entry. The worker also
//! writes an entry of its own, and the page reads it back. Two processes, one
//! store: every cache call crosses to the browser, which owns it.

use std::ffi::CString;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_ffi::*;

/// Answers the page from the cache the page wrote, and writes one of its own.
const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var url = event.request.url;\n\
                       if (url.indexOf('/app/page.html') !== -1) {\n\
                         event.respondWith(new Response(\n\
                           \"<html><body><div style='height:40px'></div>\" +\n\
                           \"<script src='/app/extra.js'></script></body></html>\",\n\
                           { status: 200, headers: { 'content-type': 'text/html' } }));\n\
                       } else if (url.indexOf('/app/extra.js') !== -1) {\n\
                         event.respondWith(caches.open('shared').then(function (cache) {\n\
                           return cache.put('/app/from-worker.txt',\n\
                             new Response('worker wrote this')).then(function () {\n\
                             return caches.match('/app/data.txt');\n\
                           });\n\
                         }).then(function (seen) {\n\
                           return seen ? seen.text() : Promise.resolve('missing');\n\
                         }).then(function (text) {\n\
                           return new Response('globalThis.fromCache = ' +\n\
                             JSON.stringify(text) + ';',\n\
                             { status: 200, headers: { 'content-type': 'text/javascript' } });\n\
                         }));\n\
                       }\n\
                     });";

/// Registers the worker and writes one entry from the page's own script.
const REGISTER_PAGE: &str = "<html><body><div style='height:40px'></div><script>\
navigator.serviceWorker.register('/sw.js');\
caches.open('shared').then(function (cache) {\
  return cache.put('/app/data.txt', new Response('page wrote this'));\
}).then(function () { globalThis.stored = 1; });\
</script></body></html>";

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

/// Poll `src` until it answers `wanted`, or the deadline passes.
fn wait_for(page: *mut SFPage, src: &str, wanted: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = String::new();
    while Instant::now() < deadline {
        seen = eval_string(page, src);
        if seen == wanted {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    seen
}

#[test]
fn the_page_and_the_host_worker_share_one_cache() {
    std::env::set_var("SF_RENDERER_BIN", binary("swiftforge-renderer"));
    std::env::set_var("SF_WORKER_HOST_BIN", binary("swiftforge-worker-host"));

    let server = Server::start();
    let register_url = server.url("/register.html");
    let page_url = server.url("/app/page.html");
    let script_url = server.url("/sw.js");

    let user_agent = cstr("cache-share-test");
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");

    let page = sf_page_create(engine);
    assert!(!page.is_null(), "tab failed: {}", last_err());
    let url = cstr(&register_url);
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "registering load failed: {}",
        last_err()
    );

    // The page's own write crossed to the browser: the page says it landed.
    assert_eq!(
        wait_for(page, "String(globalThis.stored)", "1"),
        "1",
        "the page's cache write must succeed: {}",
        last_err()
    );
    let controller = "navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled'";
    assert_eq!(
        wait_for(page, controller, &script_url),
        script_url,
        "the worker must register and activate"
    );

    // A controlled document: the worker, in its own process, reads the entry
    // the page wrote and hands its text back as the script's source.
    let url = cstr(&page_url);
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "controlled load failed: {}",
        last_err()
    );
    assert_eq!(
        wait_for(page, "String(globalThis.fromCache)", "page wrote this"),
        "page wrote this",
        "the worker must read the entry the page wrote: {}",
        last_err()
    );

    // And the entry the worker wrote is the one the page now reads.
    eval_string(
        page,
        "caches.match('/app/from-worker.txt').then(function (r) { \
           return r ? r.text() : 'missing'; \
         }).then(function (t) { globalThis.fromWorkerCache = t; });",
    );
    assert_eq!(
        wait_for(page, "String(globalThis.fromWorkerCache)", "worker wrote this"),
        "worker wrote this",
        "the page must read the entry the worker wrote: {}",
        last_err()
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A loopback HTTP server for one test: the registration document and the
/// worker's script, and nothing else.
struct Server {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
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
        let handle = std::thread::spawn(move || {
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        let _ = socket.set_nonblocking(false);
                        let head = read_head(&mut socket);
                        let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                        let body: Option<(&str, &str)> = match path.as_str() {
                            "/register.html" => Some((REGISTER_PAGE, "text/html")),
                            "/sw.js" => Some((SCRIPT, "text/javascript")),
                            _ => None,
                        };
                        match body {
                            Some((body, content_type)) => {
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
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

impl Drop for Server {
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
