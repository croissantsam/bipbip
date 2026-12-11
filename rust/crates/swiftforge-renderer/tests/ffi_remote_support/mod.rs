//! Imports, the loopback server and the C-ABI helpers shared by the `ffi_remote_*` tests.

#![allow(dead_code)]

pub use std::collections::HashMap;
pub use std::ffi::{c_char, c_void, CStr, CString};
pub use std::io::{Read, Write};
pub use std::net::{SocketAddr, TcpListener, TcpStream};
pub use std::path::PathBuf;
pub use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub use std::sync::{Arc, Mutex};
pub use std::thread::JoinHandle;
pub use std::time::{Duration, Instant};

pub use swiftforge_ffi::{
    sf_engine_create, sf_engine_destroy, sf_engine_last_error, sf_page_child_frames,
    sf_page_click_navigation, sf_page_click_new_tab, sf_page_copy_pixels, sf_page_create,
    sf_page_crash_reason, sf_page_destroy,
    sf_page_eval_number, sf_page_eval_string, sf_page_height, sf_page_is_remote,
    sf_page_load_file, sf_page_load_url, sf_page_load_url_with_referrer_policy,
    sf_page_node_count, sf_page_pointer, sf_page_render, sf_page_resolve_permission,
    sf_page_scroll_y, sf_page_set_frame_isolation, sf_page_set_permission_handler,
    sf_page_text_runs_json,
    sf_page_set_scroll, sf_page_width, SFEngine, SFEngineConfig, SFNavigation, SFPage,
};

/// The path of a request target, which may be origin-form (`/plain`) or

pub fn request_path(target: &str) -> &str {
    match target.find("://") {
        Some(at) => {
            let rest = &target[at + 3..];
            rest.find('/').map(|slash| &rest[slash..]).unwrap_or("/")
        }
        None => target,
    }
}

pub fn green(pixels: &[u8]) -> usize {
    pixels
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count()
}

pub fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [pixels[idx], pixels[idx + 1], pixels[idx + 2], pixels[idx + 3]]
}

/// The frame document's `#00ff00`, as opposed to the parent's white.
pub fn green_in(px: [u8; 4]) -> bool {
    px[1] > 150 && px[0] < 90 && px[2] < 90
}

/// Render until the isolated frame's green link box at (`x`, `y`) has been
/// composited: its own process has then loaded and painted its document.
pub fn wait_for_isolated_frame(page: *mut SFPage, x: u32, y: u32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        sf_page_render(page);
        let (width, height) = (sf_page_width(page), sf_page_height(page));
        assert!(width > 0 && height > 0, "the renderer sent no frame");
        let mut frame = vec![0u8; (width * height * 4) as usize];
        let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
        assert_eq!(copied, frame.len(), "pixel copy was short");
        if green_in(pixel(&frame, width, x, y)) {
            assert_eq!(
                sf_page_child_frames(page),
                1,
                "the frame painted but got no process of its own"
            );
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the isolated frame never painted: {} child frame(s), {}",
            sf_page_child_frames(page),
            last_error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A loaded top page whose isolated cross-site frame sits at (100, 60) and
/// holds three green 80x40 links to `/target`: `target="_blank"`, plain, and
/// `target="nom"`. It has painted when this returns, so a test can compare
/// opening a tab with navigating the frame.
pub fn isolated_frame_page() -> (TestServer, *mut SFEngine, *mut SFPage) {
    let server = TestServer::bind();
    let port = server.port();
    let frame_url = format!("http://localhost:{port}/frame");
    server.route(
        "/frame",
        "<html><body style='margin:0;background:#ffffff'>\
         <a href='/target' target='_blank' style='display:block;width:80px;height:40px;\
         background:#00ff00'></a>\
         <a href='/target' style='display:block;width:80px;height:40px;background:#00ff00'></a>\
         <a href='/target' target='nom' style='display:block;width:80px;height:40px;\
         background:#00ff00'></a></body></html>",
    );
    server.route(
        "/",
        &format!(
            "<!doctype html><html><body style='margin:0;background:#ffffff'>\
             <iframe src=\"{frame_url}\" style='position:absolute;left:100px;top:60px;\
             width:120px;height:160px;border:0'></iframe></body></html>"
        ),
    );
    server.route(
        "/target",
        "<html><body style='background:#ffffff'>target</body></html>",
    );

    let (engine, page) = remote_page();
    assert_eq!(
        sf_page_set_frame_isolation(page, true).code,
        0,
        "enabling frame isolation failed: {}",
        last_error()
    );
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );
    wait_for_isolated_frame(page, 110, 70);
    (server, engine, page)
}

/// The helper's frame kept its document: its green box at (110, 70) is still
/// what paints. A click that navigated the frame would have replaced it with
/// `/target`'s white page.
pub fn assert_frame_kept_its_document(page: *mut SFPage) {
    sf_page_render(page);
    let (width, height) = (sf_page_width(page), sf_page_height(page));
    let mut frame = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
    assert_eq!(copied, frame.len(), "pixel copy was short");
    assert!(
        green_in(pixel(&frame, width, 110, 70)),
        "the click navigated the frame instead of opening a tab"
    );
}

/// Follow a click on a link in the helper's frame through
/// `sf_page_click_navigation` and check it reaches the embedder with `target`,
/// leaving the frame's document in place.
pub fn assert_link_opens_tab(page: *mut SFPage, x: f32, y: f32, target: &str) {
    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        sf_page_click_navigation(page, x, y, &mut navigation),
        "the frame swallowed a target={target} click"
    );
    let opened = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        opened.ends_with("/target"),
        "unexpected new-tab URL: {opened}"
    );
    assert_eq!(
        unsafe { CStr::from_ptr(navigation.target) }.to_str().unwrap(),
        target
    );
    assert_frame_kept_its_document(page);
}

/// A plain link in the helper's frame is navigated by the frame itself: the
/// embedder gets no navigation and the frame's green box disappears.
pub fn assert_plain_link_navigates_frame(page: *mut SFPage) {
    let mut followed = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        !sf_page_click_navigation(page, 110.0, 120.0, &mut followed),
        "a followed click in a frame is handled there, not by the embedder"
    );
    sf_page_render(page);
    let (width, height) = (sf_page_width(page), sf_page_height(page));
    let mut frame = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
    assert_eq!(copied, frame.len(), "pixel copy was short");
    assert!(
        !green_in(pixel(&frame, width, 110, 70)),
        "a followed click left the frame where it was, so the check above proves nothing"
    );
}

/// These tests each spawn renderer processes and run their own loopback server.
/// One at a time keeps their deadlines (10 s) about behaviour rather than about
/// how many processes the machine happened to run at once.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn last_error() -> String {
    let p = sf_engine_last_error();
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// A loopback-only HTTP server with mutable routes, so one test can serve a
/// page and its cross-site frame from a single port.
pub struct TestServer {
    addr: SocketAddr,
    routes: Arc<Mutex<HashMap<String, String>>>,
    /// The request head of every request served, in order.
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    pub fn bind() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("non-blocking listener");
        let addr = listener.local_addr().expect("server address");
        let routes: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_routes = routes.clone();
        let thread_seen = seen.clone();
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &thread_routes, &thread_seen),
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        TestServer {
            addr,
            routes,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    /// The `Referer` header of every request for `path`, in order (`None` when
    /// that request carried none).
    pub fn referers_for(&self, path: &str) -> Vec<Option<String>> {
        let seen = self.seen.lock().expect("seen");
        seen.iter()
            .filter(|head| {
                head.lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .map(|target| request_path(target) == path)
                    .unwrap_or(false)
            })
            .map(|head| {
                head.lines()
                    .find(|line| line.to_ascii_lowercase().starts_with("referer:"))
                    .and_then(|line| line.split_once(':'))
                    .map(|(_, value)| value.trim().to_string())
            })
            .collect()
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn route(&self, path: &str, body: &str) {
        self.routes
            .lock()
            .expect("routes")
            .insert(path.to_string(), body.to_string());
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn serve(
    mut stream: TcpStream,
    routes: &Arc<Mutex<HashMap<String, String>>>,
    seen: &Arc<Mutex<Vec<String>>>,
) {
    // Read the head to its terminator: a client can be descheduled between
    // connecting and writing, and a half-read head would look like a request
    // for `/`. A connection that never speaks is not a request at all.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while Instant::now() < deadline {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(ref e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    if buf.is_empty() {
        return;
    }
    let request = String::from_utf8_lossy(&buf).into_owned();
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    seen.lock().expect("seen").push(request);
    let body = routes.lock().expect("routes").get(&path).cloned();
    let response = match body {
        Some(body) => format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string(),
    };
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}


/// An engine whose pages render out of process: the C ABI is pointed at the
/// renderer binary built next to this test binary.
pub fn remote_page() -> (*mut SFEngine, *mut SFPage) {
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

/// Load `html` in a fresh renderer process behind a loopback server, ask the
/// document for `/api`, and return the document's URL plus the `Referer` each
/// such request carried.
pub fn subresource_referers(html: &str) -> (String, Vec<Option<String>>) {
    let server = TestServer::bind();
    let port = server.port();
    server.route("/api", "ok");
    server.route("/", html);

    let (engine, page) = remote_page();

    let document = format!("http://127.0.0.1:{port}/");
    let url = CString::new(document.clone()).unwrap();
    let status = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(status.code, 0, "load failed: {}", last_error());

    // A page-script `fetch` is a subresource request the browser makes for the
    // renderer. Running it through `eval` keeps the session pumped while it is
    // answered, so the test does not race the load.
    let fetch = CString::new("fetch('/api')").unwrap();
    assert!(
        !sf_page_eval_string(page, fetch.as_ptr()).is_null(),
        "the fetch did not run: {}",
        last_error()
    );

    // The first `fetch` can be lost while the two processes settle, so it is
    // re-issued until one lands: this test is about the `Referer` a request
    // carries, not about how many attempts deliver it.
    // A hang guard, not a latency budget: the run just after a rebuild starts
    // processes while the disk is still busy writing them.
    let deadline = Instant::now() + Duration::from_secs(30);
    while server.referers_for("/api").is_empty() {
        let _ = sf_page_eval_string(page, fetch.as_ptr());
        sf_page_render(page);
        assert!(
            Instant::now() < deadline,
            "the fetch was never requested: {}",
            last_error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let referers = server.referers_for("/api");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    (document, referers)
}
