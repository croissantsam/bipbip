//! The thread-confinement precondition of the C ABI: every `sf_*` call must run
//! on the thread that created the engine (ADR 0041).
//!
//! Why these tests exist: a page holds `Rc`/`RefCell` state and, in production,
//! a pipe to a renderer process. None of that is `Send`, so a call from another
//! thread used to be undefined behaviour that happened to look like a normal
//! call. The guard must turn it into a refusal with code 7, must change nothing,
//! and must leave the handle allocated so the owning thread can still use it.

use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn last_err() -> String {
    unsafe {
        let p = sf_engine_last_error();
        if p.is_null() {
            "<none>".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// An engine and a page showing `html`, both created on the calling thread.
fn page_with(html: &str) -> (*mut SFEngine, *mut SFPage) {
    in_process();
    let ua = cstr("thread-test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    assert!(!engine.is_null());
    sf_engine_set_in_process_allowed(engine, true);
    let page = sf_page_create(engine);
    assert!(!page.is_null());

    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "sf-ffi-threads-{}-{}.html",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, html).expect("write the fixture");
    let file = cstr(path.to_str().expect("utf-8 path"));
    let st = sf_page_load_file(engine, page, file.as_ptr());
    let _ = std::fs::remove_file(&path);
    assert_eq!(st.code, 0, "load failed: {}", last_err());
    (engine, page)
}

#[test]
fn a_call_from_another_thread_is_refused_and_changes_nothing() {
    let (engine, page) = page_with("<p id=\"one\">one</p>");
    let before_nodes = sf_page_node_count(page);
    assert!(before_nodes > 0, "the fixture must have a document");
    assert_eq!(sf_page_set_viewport(engine, page, 400, 300, 1.0).code, 0);
    assert_eq!(sf_page_width(page), 400);

    let (e, p) = (engine as usize, page as usize);
    let (code, nodes, width, message) = std::thread::spawn(move || {
        let (engine, page) = (e as *mut SFEngine, p as *mut SFPage);
        let code = sf_page_set_viewport(engine, page, 320, 240, 1.0).code;
        let nodes = sf_page_node_count(page);
        let width = sf_page_width(page);
        // The message buffer is thread-local, so it must be read here.
        (code, nodes, width, last_err())
    })
    .join()
    .expect("the other thread");

    assert_eq!(code, 7, "a foreign thread must be refused: {message}");
    assert_eq!(nodes, 0, "a refused read answers empty, not the page's count");
    assert_eq!(width, 0);
    assert!(
        message.contains("thread"),
        "the refusal must say why: {message}"
    );

    // The page is untouched: the owning thread still sees its own viewport, its
    // own node count, and can still use the handle.
    assert_eq!(sf_page_width(page), 400);
    assert_eq!(sf_page_node_count(page), before_nodes);
    assert_eq!(sf_page_set_viewport(engine, page, 400, 300, 1.0).code, 0);
    assert_eq!(sf_page_destroy(engine, page).code, 0);
    sf_engine_destroy(engine);
}

#[test]
fn a_getter_on_the_wrong_thread_answers_empty_and_frees_nothing() {
    let (engine, page) = page_with("<p>two</p>");
    assert!(!sf_page_title(page).is_null(), "the fixture must have a title");

    let (e, p) = (engine as usize, page as usize);
    let (nodes, width, title_null, remote, back, destroy) = std::thread::spawn(move || {
        let (engine, page) = (e as *mut SFEngine, p as *mut SFPage);
        (
            sf_page_node_count(page),
            sf_page_width(page),
            sf_page_title(page).is_null(),
            sf_page_is_remote(page),
            sf_page_can_go_back(page),
            sf_page_destroy(engine, page).code,
        )
    })
    .join()
    .expect("the other thread");

    assert_eq!(nodes, 0);
    assert_eq!(width, 0);
    assert!(title_null, "a refused string call must hand back a null pointer");
    assert!(!remote);
    assert!(!back);
    assert_eq!(destroy, 7, "a foreign thread must not free the page");

    // The refused destroy freed nothing: the owning thread still owns a working
    // page, and closes it here.
    assert!(sf_page_node_count(page) > 0);
    assert_eq!(sf_page_destroy(engine, page).code, 0);
    sf_engine_destroy(engine);
}
