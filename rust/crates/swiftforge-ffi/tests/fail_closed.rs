//! Production requires a renderer process. When none can start, the document
//! must not run in the shell process: every load fails instead.

use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn temp_file(name: &str, contents: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sf_fail_closed_{}_{name}",
        std::process::id()
    ));
    std::fs::write(&path, contents).unwrap();
    path
}

fn last_error() -> String {
    let ptr = sf_engine_last_error();
    if ptr.is_null() {
        return "<none>".into();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// A production engine never enables the in-process allowance, so even an
/// explicit `SF_RENDERER=in-process` is refused. With no usable renderer the
/// load must fail rather than parsing the document in the shell process.
#[test]
fn a_production_engine_refuses_the_in_process_escape() {
    std::env::set_var("SF_RENDERER", "in-process");
    let not_a_renderer = temp_file("not-a-renderer", "not an executable");
    std::env::set_var("SF_RENDERER_BIN", &not_a_renderer);

    let user_agent = cstr("fail-closed-test");
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");
    let page = sf_page_create(engine);
    assert!(!page.is_null(), "a failed renderer must still leave a page handle");
    assert!(
        !sf_page_is_remote(page),
        "a missing renderer must not silently fall back to the shell process"
    );

    let document = temp_file(
        "document.html",
        "<html><body><script>document.body.setAttribute('data-ran', 'yes')</script></body></html>",
    );
    let status = sf_page_load_file(engine, page, cstr(document.to_str().unwrap()).as_ptr());
    assert_ne!(status.code, 0, "a document without a renderer must not load");
    let message = last_error();
    assert!(
        message.contains("renderer unavailable"),
        "the failure must name the missing renderer: {message}"
    );
    assert_eq!(
        sf_page_node_count(page),
        0,
        "the document was parsed in the shell process"
    );
    assert_eq!(sf_page_display_items(page), 0);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    remove(&not_a_renderer);
    remove(&document);
}