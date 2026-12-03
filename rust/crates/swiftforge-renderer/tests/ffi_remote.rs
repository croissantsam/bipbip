//! The C ABI driving a renderer process: what the shell calls, answered by
//! another process's engine.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use swiftforge_ffi::{
    sf_engine_create, sf_engine_destroy, sf_engine_last_error, sf_page_child_frames,
    sf_page_copy_pixels, sf_page_create, sf_page_destroy, sf_page_eval_number,
    sf_page_eval_string, sf_page_height, sf_page_is_remote, sf_page_load_file, sf_page_load_url,
    sf_page_node_count, sf_page_render, sf_page_scroll_y, sf_page_set_frame_isolation,
    sf_page_set_scroll, sf_page_width, SFEngineConfig,
};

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
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn bind() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("non-blocking listener");
        let addr = listener.local_addr().expect("server address");
        let routes: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_routes = routes.clone();
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &thread_routes),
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
            stop,
            thread: Some(thread),
        }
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

fn serve(mut stream: TcpStream, routes: &Arc<Mutex<HashMap<String, String>>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf).unwrap_or(0);
    let request = String::from_utf8_lossy(&buf[..n]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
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
    // The shell's switch and a renderer it can find.
    std::env::set_var("SF_RENDERER", "1");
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
