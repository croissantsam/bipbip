//! Reload through the C ABI: the current history entry is re-fetched in place.

use std::ffi::CString;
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
        "sf_reload_{}_{}.html",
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

#[test]
fn reload_replaces_the_document_without_growing_history() {
    let engine = engine();
    let page = sf_page_create(engine);
    assert!(!page.is_null());

    let path = temp_html("<body><p>one</p></body>");
    let loaded = cstr(path.to_str().unwrap());
    assert_eq!(sf_page_load_file(engine, page, loaded.as_ptr()).code, 0);

    let nodes = sf_page_node_count(page);
    assert_eq!(sf_page_history_len(page), 1);

    // Mutate the DOM: a reload must throw the mutation away.
    let add = cstr("document.body.appendChild(document.createElement('p'))");
    let _ = sf_page_eval_string(page, add.as_ptr());
    assert!(
        sf_page_node_count(page) > nodes,
        "the script added a node to the document"
    );

    assert_eq!(sf_page_reload(page).code, 0);
    assert_eq!(
        sf_page_node_count(page),
        nodes,
        "reload re-parsed the file instead of keeping the mutated document"
    );
    assert_eq!(
        sf_page_history_len(page),
        1,
        "a reload is not a navigation: history must not grow"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_file(path);
}

#[test]
fn reload_without_a_document_reports_an_error() {
    let engine = engine();
    let page = sf_page_create(engine);
    assert_eq!(sf_page_reload(page).code, 6, "invalid argument");
    assert_eq!(
        sf_page_reload(std::ptr::null_mut()).code,
        1,
        "invalid handle"
    );
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
