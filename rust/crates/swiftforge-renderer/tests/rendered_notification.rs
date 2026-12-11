//! A granted notification reaches the browser from a renderer page, once.
//!
//! The renderer is sandboxed (ADR 0010): it cannot show an OS notification, so
//! the page's granted text travels as one `NotificationShown` message and the
//! browser hands it to the shell's own prompt handler. This test proves the
//! whole path — prompt, grant, page task, message, handler — through the C ABI.
//!
//! The helpers are local rather than shared: the repository's crossed-process
//! test file is over the file limit and must not grow.

use std::ffi::{c_char, c_void, CStr, CString};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use swiftforge_ffi::{
    sf_engine_create, sf_engine_destroy, sf_engine_last_error, sf_page_create, sf_page_destroy,
    sf_page_is_remote, sf_page_load_url, sf_page_render, sf_page_resolve_permission,
    sf_page_set_permission_handler, SFEngine, SFEngineConfig, SFPage,
};

/// Every call the shell's handler received: `(request_id, kind, origin, detail)`.
static CALLS: Mutex<Vec<(u64, String, String, String)>> = Mutex::new(Vec::new());

/// The shell's handler: records the call, answers nothing. A prompt needs the
/// user; a delivered notification needs no answer.
extern "C" fn record(
    _user_data: *mut c_void,
    _page: *mut SFPage,
    request_id: u64,
    kind: *const c_char,
    origin: *const c_char,
    detail: *const c_char,
) {
    let read = |value: *const c_char| {
        if value.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(value) }
                .to_string_lossy()
                .into_owned()
        }
    };
    CALLS
        .lock()
        .expect("calls")
        .push((request_id, read(kind), read(origin), read(detail)));
}

fn calls_with(kind: &str) -> Vec<(u64, String, String, String)> {
    CALLS
        .lock()
        .expect("calls")
        .iter()
        .filter(|call| call.1 == kind)
        .cloned()
        .collect()
}

fn last_error() -> String {
    let pointer = sf_engine_last_error();
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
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

/// A loopback server that answers one document for `/`.
struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn bind(body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("non-blocking listener");
        let port = listener.local_addr().expect("server address").port();
        let body = body.to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, body.as_bytes()),
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        TestServer {
            port,
            stop,
            thread: Some(thread),
        }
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

fn serve(mut stream: TcpStream, body: &[u8]) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut head = Vec::new();
    let mut chunk = [0u8; 2048];
    while Instant::now() < deadline {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                head.extend_from_slice(&chunk[..n]);
                if head.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(ref error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Why: a notification is the one permission whose grant needs a second step
/// (showing it). Until the renderer forwarded that step, a real page could be
/// granted `Notification.permission === "granted"` and still never reach the
/// shell. The test grants one notification and requires exactly one delivery,
/// with the page's own title and body, and no second delivery on later frames.
#[test]
fn a_granted_notification_from_a_renderer_page_reaches_the_browser_once() {
    CALLS.lock().expect("calls").clear();

    let server = TestServer::bind(
        "<!doctype html><html><body><p>notify</p><script>\
         new Notification('Build done', { body: '3 files changed' });\
         </script></body></html>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{}/", server.port)).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    // The page asked while it loaded, with no handler: nothing was shown.
    assert!(
        calls_with("notifications").is_empty(),
        "a prompt reached the shell with no handler registered"
    );

    // The shell registers its handler and pumps: the waiting prompt arrives.
    assert_eq!(
        sf_page_set_permission_handler(page, Some(record), std::ptr::null_mut()).code,
        0,
        "a renderer page must accept a handler: {}",
        last_error()
    );
    sf_page_render(page);
    let prompts = calls_with("notifications");
    assert_eq!(prompts.len(), 1, "expected one prompt, got {prompts:?}");
    let request_id = prompts[0].0;
    assert!(
        prompts[0].3.contains("Build done"),
        "the prompt must show the page's own text: {prompts:?}"
    );

    // The user grants it. The page's grant task then shows the notification,
    // which travels to the browser as its own message.
    assert_eq!(
        sf_page_resolve_permission(page, request_id, true, std::ptr::null()).code,
        0,
        "the grant did not reach the renderer: {}",
        last_error()
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        sf_page_render(page);
        if !calls_with("notifications-shown").is_empty() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the granted notification never reached the browser: {}",
            last_error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let shown = calls_with("notifications-shown");
    assert_eq!(shown.len(), 1, "expected one delivery, got {shown:?}");
    assert_eq!(shown[0].0, 0, "a delivery needs no answer");
    assert_eq!(
        shown[0].2,
        format!("http://127.0.0.1:{}", server.port),
        "the delivery must name the document that showed it"
    );
    assert_eq!(
        shown[0].3, "Build done\n3 files changed",
        "the delivery must carry the title and the body the page passed"
    );

    // A later frame must not deliver it again: the grant is one notification,
    // not a notification per paint.
    sf_page_render(page);
    sf_page_render(page);
    assert_eq!(
        calls_with("notifications-shown").len(),
        1,
        "the notification was delivered more than once"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
