//! M10: session history (back/forward) over local fixtures.

use std::ffi::CString;

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make() -> (*mut SFEngine, *mut SFPage) {
    in_process();
    let ua = cstr("t");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let e = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(e, true);
    let p = sf_page_create(e);
    (e, p)
}

fn current_url(p: *mut SFPage) -> String {
    let ptr = sf_page_current_url(p);
    assert!(!ptr.is_null());
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn fx(name: &str) -> String {
    format!("file://{}/../../../fixtures/{}", env!("CARGO_MANIFEST_DIR"), name)
}

#[test]
fn back_and_forward() {
    let (e, p) = make();
    assert_eq!(sf_page_load_url(e, p, cstr(&fx("m1-static.html")).as_ptr()).code, 0);
    assert_eq!(sf_page_load_url(e, p, cstr(&fx("m2-interactive.html")).as_ptr()).code, 0);
    assert_eq!(sf_page_history_len(p), 2);
    assert!(sf_page_can_go_back(p));
    assert!(!sf_page_can_go_forward(p));
    assert_eq!(current_url(p), fx("m2-interactive.html"));

    // Back to the first page: the URL the embedder reads follows the entry the
    // page is showing now, which is what keeps a tab's address bar honest.
    assert_eq!(sf_page_go_back(e, p).code, 0);
    assert!(!sf_page_can_go_back(p));
    assert!(sf_page_can_go_forward(p));
    assert_eq!(current_url(p), fx("m1-static.html"));

    // Forward again.
    assert_eq!(sf_page_go_forward(e, p).code, 0);
    assert!(sf_page_can_go_back(p));
    assert!(!sf_page_can_go_forward(p));
    assert_eq!(current_url(p), fx("m2-interactive.html"));

    sf_page_destroy(e, p);
    sf_engine_destroy(e);
}

#[test]
fn cannot_go_back_at_start() {
    let (e, p) = make();
    assert!(!sf_page_can_go_back(p));
    assert!(sf_page_current_url(p).is_null(), "no entry, no URL");
    assert_ne!(sf_page_go_back(e, p).code, 0);
    sf_page_destroy(e, p);
    sf_engine_destroy(e);
}