//! The permission prompt crosses the process split: the renderer asks, the shell answers.

mod ffi_remote_support;

use ffi_remote_support::*;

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
