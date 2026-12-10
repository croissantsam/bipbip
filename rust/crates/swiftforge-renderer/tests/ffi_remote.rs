//! The C ABI driving a renderer process: what the shell calls, answered by
//! another process's engine.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use swiftforge_ffi::{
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
/// absolute-form (`http://host/plain`, as a proxy-style client sends it).
fn request_path(target: &str) -> &str {
    match target.find("://") {
        Some(at) => {
            let rest = &target[at + 3..];
            rest.find('/').map(|slash| &rest[slash..]).unwrap_or("/")
        }
        None => target,
    }
}

fn green(pixels: &[u8]) -> usize {
    pixels
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count()
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [pixels[idx], pixels[idx + 1], pixels[idx + 2], pixels[idx + 3]]
}

/// The frame document's `#00ff00`, as opposed to the parent's white.
fn green_in(px: [u8; 4]) -> bool {
    px[1] > 150 && px[0] < 90 && px[2] < 90
}

/// Render until the isolated frame's green link box at (`x`, `y`) has been
/// composited: its own process has then loaded and painted its document.
fn wait_for_isolated_frame(page: *mut SFPage, x: u32, y: u32) {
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
fn isolated_frame_page() -> (TestServer, *mut SFEngine, *mut SFPage) {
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
fn assert_frame_kept_its_document(page: *mut SFPage) {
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
fn assert_link_opens_tab(page: *mut SFPage, x: f32, y: f32, target: &str) {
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
fn assert_plain_link_navigates_frame(page: *mut SFPage) {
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
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn last_error() -> String {
    let p = sf_engine_last_error();
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// A loopback-only HTTP server with mutable routes, so one test can serve a
/// page and its cross-site frame from a single port.
struct TestServer {
    addr: SocketAddr,
    routes: Arc<Mutex<HashMap<String, String>>>,
    /// The request head of every request served, in order.
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn bind() -> Self {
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
    fn referers_for(&self, path: &str) -> Vec<Option<String>> {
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

    fn port(&self) -> u16 {
        self.addr.port()
    }

    fn route(&self, path: &str, body: &str) {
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

fn serve(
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

#[test]
fn c_abi_runs_on_the_renderer_process() {
    let _serial = serial();
    // No switch: a production page must find and use a renderer by default.
    std::env::remove_var("SF_RENDERER");
    // An explicitly selected renderer (e.g. the copy inside the app bundle)
    // wins, so this test can also verify a packaged binary.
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
    assert!(
        sf_page_is_remote(page),
        "SF_RENDERER=1 should have produced a renderer process (check sf_engine_last_error)"
    );

    let path: PathBuf = std::env::temp_dir().join("swiftforge-remote-ffi.html");
    std::fs::write(
        &path,
        "<html><body><div style='height:2000px'></div><script>\
         document.body.style.backgroundColor = '#00ff00'; window.n = 7;</script></body></html>",
    )
    .unwrap();
    let c_path = CString::new(path.to_string_lossy().as_ref()).unwrap();
    let status = sf_page_load_file(std::ptr::null_mut(), page, c_path.as_ptr());
    assert_eq!(status.code, 0, "load failed");

    let (width, height) = (sf_page_width(page), sf_page_height(page));
    assert!(
        width > 0 && height > 0,
        "the renderer sent no frame: {width}x{height}"
    );
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert!(
        green(&pixels) > 1000,
        "the page's script ran in the renderer but its green never reached the shell: {} px",
        green(&pixels)
    );

    let number = CString::new("window.n + 1").unwrap();
    assert_eq!(sf_page_eval_number(page, number.as_ptr()), 8.0);
    let text = CString::new("String(window.n)").unwrap();
    let out = sf_page_eval_string(page, text.as_ptr());
    assert!(!out.is_null(), "eval_string returned null");
    assert_eq!(unsafe { CStr::from_ptr(out) }.to_str().unwrap(), "7");
    assert!(sf_page_node_count(page) > 3, "node count came back empty");

    // Per-frame state is cached, so a scroll is followed by a cached read.
    sf_page_set_scroll(page, 120.0);
    let scrolled = sf_page_scroll_y(page);
    assert!(
        (scrolled - 120.0).abs() < 0.5,
        "scroll_y after scrolling to 120: {scrolled}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_file(&path);
}

/// The shell's switch for out-of-process iframes: a cross-site frame leaves the
/// parent's renderer, gets its own process, and its pixels arrive composited in
/// the frame the shell reads.
#[test]
fn c_abi_isolates_cross_site_frames() {
    let _serial = serial();
    std::env::set_var("SF_RENDERER", "1");
    let renderer = std::env::var("SF_RENDERER_BIN")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")));
    std::env::set_var("SF_RENDERER_BIN", &renderer);

    let server = TestServer::bind();
    let port = server.port();
    // `localhost` and `127.0.0.1` are two sites under the phase-1 rule (scheme +
    // exact host), so this frame is cross-site and both hosts resolve locally.
    let frame_url = format!("http://localhost:{port}/frame");
    server.route(
        "/frame",
        "<html><body style='margin:0'>\
         <div style='width:120px;height:80px;background-color:#00ff00'></div>\
         </body></html>",
    );
    server.route(
        "/",
        &format!(
            "<!doctype html><html><body style=\"margin:0;background:#ffffff\">\
             <iframe src=\"{frame_url}\" style=\"width:120px;height:80px;border:0\"></iframe>\
             <div style=\"height:600px\"></div></body></html>"
        ),
    );

    let user_agent = CString::new("swiftforge-test").unwrap();
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");
    let page = sf_page_create(engine);
    assert!(!page.is_null(), "page creation failed");
    assert!(
        sf_page_is_remote(page),
        "frame isolation needs the renderer process"
    );

    // Opt-in: the shell asks for isolation before the document loads.
    let status = sf_page_set_frame_isolation(page, true);
    assert_eq!(status.code, 0, "enabling frame isolation failed: {}", last_error());

    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    let status = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(status.code, 0, "load failed: {}", last_error());

    // The parent's first frame reports the box; the child's pixels arrive once
    // its own process has rendered, so poll (bounded) the way a shell repaint
    // would.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        sf_page_render(page);
        let width = sf_page_width(page);
        let height = sf_page_height(page);
        assert!(width > 0 && height > 0, "the renderer sent no frame");
        let mut frame = vec![0u8; (width * height * 4) as usize];
        let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
        assert_eq!(copied, frame.len(), "pixel copy was short");

        let inside = pixel(&frame, width, 10, 10);
        if green_in(inside) {
            assert_eq!(
                sf_page_child_frames(page),
                1,
                "the frame painted but got no process of its own"
            );
            let below = pixel(&frame, width, 10, 100);
            assert!(
                below[0] > 200 && below[1] > 200 && below[2] > 200,
                "the page below the frame box is not white: {below:?}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the isolated frame never painted: {} child frame(s), pixel {:?}, green px {}, {}",
            sf_page_child_frames(page),
            inside,
            green(&frame),
            last_error()
        );
    }

    // Opt-in, not default: the same page without the call keeps its frame
    // inside the parent's renderer, exactly as before.
    let control = sf_page_create(engine);
    assert!(!control.is_null(), "control page creation failed");
    let status = sf_page_load_url(engine, control, url.as_ptr());
    assert_eq!(status.code, 0, "control load failed: {}", last_error());
    assert_eq!(
        sf_page_child_frames(control),
        0,
        "isolation must stay opt-in"
    );

    sf_page_destroy(engine, control);
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// An engine whose pages render out of process: the C ABI is pointed at the
/// renderer binary built next to this test binary.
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

/// Load `html` in a fresh renderer process behind a loopback server, ask the
/// document for `/api`, and return the document's URL plus the `Referer` each
/// such request carried.
fn subresource_referers(html: &str) -> (String, Vec<Option<String>>) {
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

/// A document's `<meta name="referrer">`, read by the renderer, reaches the
/// browser broker: the subresource request the browser makes for it carries no
/// `Referer`.
#[test]
fn meta_referrer_policy_reaches_the_browser_broker() {
    let _serial = serial();
    let (_document, referers) = subresource_referers(
        "<!doctype html><html><head><meta name='referrer' content='no-referrer'></head><body></body></html>",
    );
    assert!(
        referers.iter().all(Option::is_none),
        "the <meta> policy did not reach the browser broker: {referers:?}"
    );
}

/// The control: the same document without a `<meta>` referrer sends the engine
/// default, so the empty header above is a policy at work and not a request
/// that never happened.
#[test]
fn a_document_without_a_meta_referrer_sends_the_default_referrer() {
    let _serial = serial();
    let (document, referers) =
        subresource_referers("<!doctype html><html><body></body></html>");
    assert!(
        !referers.is_empty() && referers.iter().all(|referer| referer.as_deref() == Some(&document)),
        "the default policy must send the document URL ({document}): {referers:?}"
    );
}

/// A top-level link's `rel="noreferrer"` travels with the navigation the
/// embedder receives, and suppresses the `Referer` of the document request it
/// asks the browser to make — while the same link without it sends the current
/// document's URL.
#[test]
fn a_top_level_link_carries_its_policy_to_the_load() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    let document = format!("http://127.0.0.1:{port}/");
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'>\
         <a rel='noreferrer' href='/noref' style='display:block;width:200px;height:100px'>a</a>\
         <a href='/plain' style='display:block;width:200px;height:100px'>b</a>\
         </body></html>",
    );
    server.route("/noref", "<!doctype html><html><body>noref</body></html>");
    server.route("/plain", "<!doctype html><html><body>plain</body></html>");

    let (engine, page) = remote_page();
    let url = CString::new(document.clone()).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };

    // The link without `rel` names no policy, so the load sends the document's
    // URL as before.
    assert!(sf_page_click_navigation(page, 10.0, 150.0, &mut navigation));
    assert!(
        navigation.referrer_policy.is_null(),
        "a link without rel named a policy"
    );
    let plain = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(plain.ends_with("/plain"), "unexpected target: {plain}");
    let plain = CString::new(plain).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, plain.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert_eq!(
        server.referers_for("/plain"),
        vec![Some(document.clone())],
        "the default policy must send the document URL"
    );

    // The `rel="noreferrer"` link: the navigation carries its policy, and the
    // document request it governs carries no `Referer`.
    let url = CString::new(document.clone()).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert!(sf_page_click_navigation(page, 10.0, 10.0, &mut navigation));
    let policy = unsafe { CStr::from_ptr(navigation.referrer_policy) }
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(policy, "no-referrer");
    let target = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(target.ends_with("/noref"), "unexpected target: {target}");
    let target = CString::new(target).unwrap();
    let policy = CString::new(policy).unwrap();
    assert_eq!(
        sf_page_load_url_with_referrer_policy(engine, page, target.as_ptr(), policy.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert!(
        server.referers_for("/noref").iter().all(Option::is_none),
        "the link's no-referrer policy did not reach the document request: {:?}",
        server.referers_for("/noref")
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A link preview and a link's `target` cross the process split: the renderer
/// answers the hit test, and the click that follows carries the target to the
/// embedder.
#[test]
fn a_link_preview_and_target_cross_the_process_split() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'>\
         <a href='/next' target='_blank' style='display:block;width:200px;height:100px'>a</a>\
         <a href='/plain' style='display:block;width:200px;height:100px'>b</a>\
         </body></html>",
    );
    server.route("/next", "<!doctype html><html><body>next</body></html>");
    server.route("/plain", "<!doctype html><html><body>plain</body></html>");

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let mut link = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        sf_page_pointer(page, 10.0, 10.0, &mut link),
        "the pointer move reported no change"
    );
    let preview = unsafe { CStr::from_ptr(link.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(preview.ends_with("/next"), "unexpected link: {preview}");
    assert_eq!(
        unsafe { CStr::from_ptr(link.target) }.to_str().unwrap(),
        "_blank"
    );
    assert!(link.referrer_policy.is_null());

    // The control: the link below names no target.
    assert!(sf_page_pointer(page, 10.0, 150.0, &mut link));
    assert!(link.target.is_null(), "a link without target named one");

    // Following the blank link carries the target with the navigation.
    let mut clicked = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_click_navigation(page, 10.0, 10.0, &mut clicked));
    assert_eq!(
        unsafe { CStr::from_ptr(clicked.target) }.to_str().unwrap(),
        "_blank"
    );
    assert!(unsafe { CStr::from_ptr(clicked.url) }
        .to_str()
        .unwrap()
        .ends_with("/next"));

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A pointer over an isolated frame is relayed in the frame's own coordinates:
/// the child repaints, but the top document still owns the link preview, so the
/// answer carries no link (the in-process hit test stops at the frame box too).
#[test]
fn a_pointer_over_an_isolated_frame_repaints_without_a_link_preview() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    // `localhost` and `127.0.0.1` are two sites under the phase-1 rule, and the
    // frame sits at an offset so a relay that forgot to translate the point
    // would land outside the child's link.
    let frame_url = format!("http://localhost:{port}/frame");
    server.route(
        "/frame",
        "<html><body style='margin:0;background:#ffffff'>\
         <a href='/target' style='display:block;width:80px;height:40px;background:#00ff00'></a>\
         </body></html>",
    );
    server.route(
        "/",
        &format!(
            "<!doctype html><html><body style='margin:0;background:#ffffff'>\
             <iframe src=\"{frame_url}\" style='position:absolute;left:100px;top:60px;\
             width:120px;height:80px;border:0'></iframe>\
             <a href='/top' style='position:absolute;left:0;top:200px;display:block;\
             width:120px;height:40px'>top</a></body></html>"
        ),
    );
    server.route("/target", "target");
    server.route("/top", "top");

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

    // The child paints its link box green; wait for it the way a repaint would.
    wait_for_isolated_frame(page, 110, 70);

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    // Entering the frame starts the child's hover on its link.
    assert!(
        sf_page_pointer(page, 110.0, 70.0, &mut navigation),
        "the frame's hover was not relayed"
    );
    assert!(
        navigation.url.is_null(),
        "an isolated frame must not preview its link in the top document"
    );

    // Still over the frame, now off the link: the top document's hover set does
    // not change, so only the child's can explain this repaint.
    assert!(
        sf_page_pointer(page, 210.0, 130.0, &mut navigation),
        "the frame's own hover change was not relayed"
    );
    assert!(
        navigation.url.is_null(),
        "an isolated frame must not preview its link in the top document"
    );

    // Outside the frame, the top document's own link still previews.
    assert!(
        sf_page_pointer(page, 10.0, 210.0, &mut navigation),
        "the top document's hover did not repaint"
    );
    assert!(
        unsafe { CStr::from_ptr(navigation.url) }
            .to_str()
            .unwrap()
            .ends_with("/top"),
        "the top document lost its link preview"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A new-tab click resolves a link inside an isolated frame without following
/// it there: the shell gets the URL and target, and the frame keeps its
/// document.
#[test]
fn a_new_tab_click_in_an_isolated_frame_opens_it_instead_of_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    // The top document has no link at that point (only the iframe box), so a
    // resolved `/target` can only come from the frame's own document.
    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        sf_page_click_new_tab(page, 110.0, 70.0, &mut navigation),
        "the frame's link was not resolved for a new tab"
    );
    let opened = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(opened.ends_with("/target"), "unexpected new-tab URL: {opened}");
    assert_eq!(
        unsafe { CStr::from_ptr(navigation.target) }.to_str().unwrap(),
        "_blank"
    );

    assert_frame_kept_its_document(page);

    // Control: a followed click on the plain link below does navigate the
    // frame, so the green pixel above would have shown it.
    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A plain click on `target="_blank"` inside an isolated frame reaches the
/// embedder, which opens a tab, instead of loading the link in the frame.
#[test]
fn a_blank_link_in_an_isolated_frame_reaches_the_embedder_without_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    assert_link_opens_tab(page, 110.0, 70.0, "_blank");

    // Control: the plain link below is navigated by the frame itself, so the
    // pixel check above would have seen a navigation.
    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A named target has no browsing context to reuse in the shell, so a click on
/// it inside an isolated frame opens a tab instead of navigating the frame.
#[test]
fn a_named_target_link_in_an_isolated_frame_reaches_the_embedder_without_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    assert_link_opens_tab(page, 110.0, 160.0, "nom");

    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// `:hover` crosses the process split: the renderer decides what is under the
/// pointer, and the repaint it triggers reaches the shell's pixels.
#[test]
fn a_hover_rule_repaints_the_renderers_page() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'><style>\
         div { width: 200px; height: 150px; background: #ff0000 }\
         div:hover { background: #00ff00 }\
         </style><div></div></body></html>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let (width, height) = (sf_page_width(page), sf_page_height(page));
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert_eq!(green(&pixels), 0, "the div starts red");

    assert!(
        sf_page_pointer(page, 10.0, 10.0, std::ptr::null_mut()),
        "the hover must repaint"
    );
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert!(
        green(&pixels) > 1000,
        "the hover rule did not reach the shell's pixels: {} green",
        green(&pixels)
    );

    assert!(
        !sf_page_pointer(page, 15.0, 15.0, std::ptr::null_mut()),
        "the same element under the pointer must not repaint again"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The face crosses the process split: the renderer's frame carries the family,
/// weight and slope through IPC, and the JSON the shell reads has them.
#[test]
fn the_resolved_face_crosses_the_process_split() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><p style='font-family: Menlo; font-weight: 700; font-style: italic; \
         margin: 0'>Face</p>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let json = unsafe { CStr::from_ptr(sf_page_text_runs_json(page)) }
        .to_string_lossy()
        .into_owned();
    assert!(json.contains("\"family\":\"Menlo\""), "{json}");
    assert!(json.contains("\"weight\":700"), "{json}");
    assert!(json.contains("\"italic\":true"), "{json}");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The reason a renderer died crosses the C ABI: the shell reads it with
/// `sf_page_crash_reason` and shows that instead of a generic message.
#[cfg(target_os = "macos")]
#[test]
fn c_abi_reports_why_the_renderer_died() {
    use std::ffi::c_void;

    extern "C" {
        fn proc_listchildpids(ppid: i32, buffer: *mut c_void, size: i32) -> i32;
        fn proc_name(pid: i32, buffer: *mut c_void, size: u32) -> i32;
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;

    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("sf-crash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let document = dir.join("page.html");
    std::fs::write(&document, "<html><body><p>alive</p></body></html>").expect("page");

    let (engine, page) = remote_page();
    let path = CString::new(document.to_string_lossy().into_owned()).expect("path");
    let status = sf_page_load_file(engine, page, path.as_ptr());
    assert_eq!(status.code, 0, "load failed: {}", last_error());

    let mut pids = [0i32; 32];
    let filled = unsafe {
        proc_listchildpids(
            std::process::id() as i32,
            pids.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(&pids) as i32,
        )
    };
    // A count of pids, zero-padded to the buffer: entries past it stay 0.
    let count = (filled.max(0) as usize).min(pids.len());
    let renderers: Vec<i32> = pids[..count]
        .iter()
        .copied()
        .filter(|pid| {
            let mut name = [0u8; 64];
            let length = unsafe {
                proc_name(*pid, name.as_mut_ptr() as *mut c_void, name.len() as u32)
            };
            length > 0
                && String::from_utf8_lossy(&name[..length as usize]).contains("swiftforge-renderer")
        })
        .collect();
    assert!(!renderers.is_empty(), "the tab runs in its own process");
    for pid in &renderers {
        unsafe { kill(*pid, SIGKILL) };
    }

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut reason = None;
    while Instant::now() < deadline {
        sf_page_render(page);
        let raw = sf_page_crash_reason(page);
        if !raw.is_null() {
            reason = Some(unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned());
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let reason = reason.expect("the reason must cross the C ABI");
    assert!(reason.contains("renderer"), "reason = {reason}");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The id of the last prompt the shell was asked, or `NO_PROMPT`.
const NO_PROMPT: u64 = u64::MAX;
static LAST_PROMPT: AtomicU64 = AtomicU64::new(NO_PROMPT);
static PROMPT_KINDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The shell's prompt callback: record what the page asked, answer nothing.
/// A shell shows the prompt and answers later, through
/// `sf_page_resolve_permission`.
extern "C" fn record_prompt(
    _user_data: *mut c_void,
    _page: *mut SFPage,
    request_id: u64,
    kind: *const c_char,
    _origin: *const c_char,
    _detail: *const c_char,
) {
    LAST_PROMPT.store(request_id, Ordering::SeqCst);
    if let Some(kind) = unsafe { kind.as_ref() } {
        PROMPT_KINDS
            .lock()
            .expect("lock")
            .push(unsafe { CStr::from_ptr(kind) }.to_string_lossy().into_owned());
    }
}

fn eval_remote(page: *mut SFPage, src: &str) -> String {
    let src = CString::new(src).unwrap();
    let value = sf_page_eval_string(page, src.as_ptr());
    if value.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned()
}

/// A page in a renderer process can be prompted, and its script hears the
/// user's refusal.
///
/// Why: until this path existed, `sf_page_set_permission_handler` failed closed
/// for every production page, so no site could ever ask for a position, the
/// clipboard or a notification — the device APIs worked only in the in-process
/// test engine. The prompt now travels as a message: the renderer asks, the
/// browser holds it, the shell shows it, and the answer goes back to the page
/// that asked.
#[test]
fn a_prompt_from_a_renderer_page_reaches_the_shell_and_its_denial_returns() {
    let _serial = serial();
    LAST_PROMPT.store(NO_PROMPT, Ordering::SeqCst);
    PROMPT_KINDS.lock().expect("lock").clear();

    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><html><body><p>ask</p><script>\
         navigator.geolocation.getCurrentPosition(\
           function () { globalThis.__r = 'granted'; },\
           function (e) { globalThis.__r = e.code + ' ' + e.message; });\
         </script></body></html>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    // The page asked while it loaded, with no handler installed: the prompt is
    // held, not answered, and nothing reached the page.
    assert_eq!(
        LAST_PROMPT.load(Ordering::SeqCst),
        NO_PROMPT,
        "a prompt was shown with no handler registered"
    );
    assert_eq!(
        eval_remote(page, "String(globalThis.__r)"),
        "undefined",
        "an unanswered prompt must not deliver anything"
    );

    // The shell registers its callback; the waiting prompt arrives at once.
    assert_eq!(
        sf_page_set_permission_handler(page, Some(record_prompt), std::ptr::null_mut()).code,
        0,
        "a renderer page must accept a handler: {}",
        last_error()
    );
    sf_page_render(page);
    let request_id = LAST_PROMPT.swap(NO_PROMPT, Ordering::SeqCst);
    assert_ne!(
        request_id,
        NO_PROMPT,
        "the shell was never asked: {}",
        last_error()
    );
    assert_eq!(
        PROMPT_KINDS.lock().expect("lock").as_slice(),
        ["geolocation"],
        "the prompt must name the feature the page asked for"
    );

    // The user refuses. The page hears its own error at its next task.
    assert_eq!(
        sf_page_resolve_permission(page, request_id, false, std::ptr::null()).code,
        0,
        "the answer did not reach the renderer: {}",
        last_error()
    );
    sf_page_render(page);
    assert_eq!(
        eval_remote(page, "String(globalThis.__r)"),
        "1 the user denied the request",
        "a refusal reaches the page as the error its API reports"
    );

    // Nothing was granted: a second prompt for the same page is a new id, and
    // an id that already settled is not settled again.
    assert_ne!(
        sf_page_resolve_permission(page, request_id, true, std::ptr::null()).code,
        0,
        "an id that is not waiting must be refused, not settled twice"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
