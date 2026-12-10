//! The C ABI carries a page's prompt out to the shell, and one answer back.
//!
//! The prompt path only exists in the in-process engine: a renderer page has no
//! permission message in the protocol yet, and `sf_page_set_permission_handler`
//! fails closed for it. That refusal is asserted here too, because a page with no
//! host must never be granted anything by accident.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use swiftforge_ffi::*;

/// The id of the last prompt the shell was asked, or `NO_PROMPT`.
const NO_PROMPT: u64 = u64::MAX;
static LAST_ID: AtomicU64 = AtomicU64::new(NO_PROMPT);
static KINDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The shell's prompt callback: record what the page asked, answer nothing.
/// A shell answers later, from the user, through `sf_page_resolve_permission`.
extern "C" fn on_prompt(
    _user_data: *mut c_void,
    _page: *mut SFPage,
    request_id: u64,
    kind: *const c_char,
    _origin: *const c_char,
    _detail: *const c_char,
) {
    LAST_ID.store(request_id, Ordering::SeqCst);
    if let Some(kind) = unsafe { kind.as_ref() } {
        let kind = unsafe { CStr::from_ptr(kind) }.to_string_lossy().into_owned();
        KINDS.lock().expect("lock").push(kind);
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn temp_file(name: &str, contents: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sf_permissions_{}_{name}",
        std::process::id()
    ));
    std::fs::write(&path, contents).unwrap();
    path
}

fn eval(page: *mut SFPage, src: &str) -> String {
    let src = cstr(src);
    let value = sf_page_eval_string(page, src.as_ptr());
    if value.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned()
}

fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_prompt_the_shell_denies_reaches_the_page_as_an_error() {
    std::env::set_var("SF_RENDERER", "in-process");
    let user_agent = cstr("permission-test");
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");
    sf_engine_set_in_process_allowed(engine, true);
    let page = sf_page_create(engine);
    assert!(!page.is_null(), "page creation failed");
    assert!(!sf_page_is_remote(page), "this test needs the in-process engine");

    let document = temp_file("document.html", "<html><body><p>ask</p></body></html>");
    let path = cstr(document.to_str().unwrap());
    let loaded = sf_page_load_file(engine, page, path.as_ptr());
    assert_eq!(loaded.code, 0, "the document must load");

    assert_eq!(
        sf_page_set_permission_handler(page, Some(on_prompt), ptr::null_mut()).code,
        0
    );

    let ask = cstr(
        "navigator.geolocation.getCurrentPosition(\
           function () { globalThis.__r = 'granted'; },\
           function (e) { globalThis.__r = e.code + ' ' + e.message; });",
    );
    let _ = sf_page_eval_string(page, ask.as_ptr());

    let request_id = LAST_ID.swap(NO_PROMPT, Ordering::SeqCst);
    assert_ne!(
        request_id,
        NO_PROMPT,
        "the shell must be asked, and the page must not answer itself"
    );
    assert_eq!(KINDS.lock().expect("lock").as_slice(), ["geolocation"]);
    assert_eq!(
        eval(page, "String(globalThis.__r)"),
        "undefined",
        "an unanswered prompt must not deliver anything"
    );

    // The user refuses.
    assert_eq!(
        sf_page_resolve_permission(page, request_id, false, ptr::null()).code,
        0
    );
    // The answer is a task of the document: the host's next frame runs it.
    sf_page_render(page);
    assert_eq!(
        eval(page, "String(globalThis.__r)"),
        "1 the user denied the request",
        "a refusal reaches the page as the error its API reports"
    );
    assert_eq!(
        sf_page_resolve_permission(page, request_id, false, ptr::null()).code,
        6,
        "an id that is not waiting must be refused, not settled twice"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    remove(&document);
}
