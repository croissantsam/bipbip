//! A load that a renderer process runs, stepped over the C ABI (ADR 0054, D2
//! and D3): `begin_load` returns an id at once, the pump waits for the
//! renderer's frame, and a stop keeps the tab as it was.
//!
//! The page is served from a loopback socket and rendered by a real renderer
//! process, so a commit here means a document crossed a pipe, not a table
//! lookup. `ffi_remote.rs` holds the other remote tests; this file is separate
//! because that one is over the file limit and must shrink, not grow.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use swiftforge_ffi::*;

/// A loopback HTTP server that answers every path from a table.
struct Server {
    port: u16,
    routes: Arc<Mutex<HashMap<String, String>>>,
}

impl Server {
    fn bind() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let routes: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let thread_routes = routes.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let read = stream.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..read]).into_owned();
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .map(|target| {
                        target
                            .find("://")
                            .map(|at| {
                                let rest = &target[at + 3..];
                                rest.find('/').map(|i| &rest[i..]).unwrap_or("/")
                            })
                            .unwrap_or_else(|| Some(target))
                            .unwrap_or("/")
                            .to_string()
                    })
                    .unwrap_or_else(|| "/".into());
                let body = thread_routes
                    .lock()
                    .expect("routes")
                    .get(&path)
                    .cloned()
                    .unwrap_or_else(|| "<html><body>missing</body></html>".into());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Server { port, routes }
    }

    fn route(&self, path: &str, body: &str) {
        self.routes
            .lock()
            .expect("routes")
            .insert(path.to_string(), body.to_string());
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

/// One engine and page, rendered by a real renderer process.
fn remote_page() -> (*mut SFEngine, *mut SFPage) {
    std::env::set_var("SF_RENDERER", "1");
    let renderer = std::env::var("SF_RENDERER_BIN")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")));
    std::env::set_var("SF_RENDERER_BIN", &renderer);

    let user_agent = CString::new("swiftforge-test").unwrap();
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");
    let page = sf_page_create(engine);
    assert!(!page.is_null(), "page creation failed");
    assert!(sf_page_is_remote(page), "this test needs the renderer process");
    (engine, page)
}

fn last_error() -> String {
    let p = sf_engine_last_error();
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// Every pixel of the page, as the shell reads them.
fn frame_pixels(page: *mut SFPage) -> Vec<u8> {
    let (width, height) = (sf_page_width(page), sf_page_height(page));
    let mut frame = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
    assert_eq!(copied, frame.len(), "pixel copy was short");
    frame
}

/// How many pixels are green enough to be the page's background.
fn green(pixels: &[u8]) -> usize {
    pixels
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count()
}

/// The address the page would show.
fn current_url(page: *mut SFPage) -> String {
    let p = sf_page_current_url(page);
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The stepped load over the wire: `begin_load` returns at once, the pump waits
/// for the frame, and a stop keeps the pixels and the address the tab had.
#[test]
fn a_remote_load_is_stepped_and_a_stop_keeps_the_tab() {
    let server = Server::bind();
    server.route(
        "/",
        "<html><body style='margin:0;background:#00ff00'>one</body></html>",
    );
    server.route(
        "/two",
        "<html><body style='margin:0;background:#ff0000'>two</body></html>",
    );
    let (engine, page) = remote_page();

    // The first document, in one call, so the tab has pixels and an address.
    let one = CString::new(server.url("/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, one.as_ptr()).code,
        0,
        "load: {}",
        last_error()
    );
    let before = frame_pixels(page);
    assert!(green(&before) > 10_000, "the first document painted green");
    let address_before = current_url(page);

    // A second document, stopped before the renderer's frame is read.
    let two = CString::new(server.url("/two")).unwrap();
    let mut load = 0u64;
    assert_eq!(
        sf_page_begin_load(engine, page, two.as_ptr(), std::ptr::null(), &mut load).code,
        0,
        "begin: {}",
        last_error()
    );
    assert_ne!(load, 0, "a load has an id");
    assert_eq!(sf_page_current_load(engine, page), load);
    assert_eq!(
        sf_page_cancel_load(engine, page, load).code,
        0,
        "cancel: {}",
        last_error()
    );

    let st = sf_page_pump_load(engine, page, 0);
    assert_eq!(
        st.code,
        8,
        "a stopped load answers SF_ERR_CANCELLED, saw {} ({})",
        st.code,
        last_error()
    );
    assert_eq!(sf_page_current_load(engine, page), 0, "nothing is in flight");

    // Nothing of the stopped document reached the tab, not even its address.
    assert_eq!(
        frame_pixels(page),
        before,
        "the pixels are the ones that were on screen"
    );
    assert_eq!(current_url(page), address_before, "the address did not move");
}

/// A stepped load that is allowed to finish commits: the id clears, the pixels
/// are the new document's, and the address is the URL that was asked for.
#[test]
fn a_remote_load_commits_when_its_frame_arrives() {
    let server = Server::bind();
    server.route(
        "/",
        "<html><body style='margin:0;background:#00ff00'>steps</body></html>",
    );
    let (engine, page) = remote_page();
    let url = server.url("/");
    let url_c = CString::new(url.clone()).unwrap();
    let mut load = 0u64;
    assert_eq!(
        sf_page_begin_load(engine, page, url_c.as_ptr(), std::ptr::null(), &mut load).code,
        0,
        "begin: {}",
        last_error()
    );
    assert_ne!(load, 0);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut steps = 0;
    while sf_page_current_load(engine, page) != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "no commit in 20s: {}",
            last_error()
        );
        let st = sf_page_pump_load(engine, page, 50);
        assert_eq!(st.code, 0, "pump: {}", last_error());
        steps += 1;
        assert!(steps < 400, "the load never ended");
    }

    let pixels = frame_pixels(page);
    assert!(green(&pixels) > 10_000, "the document painted green");
    assert_eq!(current_url(page), url, "the address is the URL that loaded");
}
