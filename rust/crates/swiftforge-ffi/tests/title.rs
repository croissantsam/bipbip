//! The document title through the C ABI: what a window caption reads.

use std::ffi::{CStr, CString};
use std::path::PathBuf;

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn temp_html(html: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "sf_title_{}_{}.html",
        std::process::id(),
        html.len()
    ));
    std::fs::write(&path, html).unwrap();
    path
}

fn engine() -> *mut SFEngine {
    in_process();
    let ua = cstr("test-agent");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    assert!(!engine.is_null());
    engine
}

fn read_title(page: *mut SFPage) -> String {
    let title = sf_page_title(page);
    assert!(!title.is_null(), "a page answers with a pointer");
    unsafe { CStr::from_ptr(title) }.to_str().unwrap().to_string()
}

#[test]
fn the_page_reports_the_document_title() {
    let engine = engine();
    let page = sf_page_create(engine);
    assert!(!page.is_null());

    let path = temp_html(
        "<html><head><title>From file</title></head><body><p>x</p></body></html>",
    );
    let loaded = cstr(path.to_str().unwrap());
    assert_eq!(sf_page_load_file(engine, page, loaded.as_ptr()).code, 0);

    assert_eq!(read_title(page), "From file");

    // A script can rewrite it; the next read sees the new element text.
    let set = cstr("document.title = 'From script'");
    let _ = sf_page_eval_string(page, set.as_ptr());
    assert_eq!(read_title(page), "From script");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_page_without_a_document_reports_an_empty_title() {
    let engine = engine();
    let page = sf_page_create(engine);

    assert_eq!(read_title(page), "");
    assert!(
        sf_page_title(std::ptr::null_mut()).is_null(),
        "a null page has no title to report"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
