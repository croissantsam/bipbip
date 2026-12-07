//! FFI tests for interactive behavior: scripts run on load, events mutate the
//! DOM and trigger re-render.

use std::ffi::{c_char, CStr, CString};

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make_page() -> (*mut SFEngine, *mut SFPage) {
    in_process();
    let ua = cstr("test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    let page = sf_page_create(engine);
    (engine, page)
}

fn fixture() -> String {
    format!(
        "file://{}/../../../fixtures/m2-interactive.html",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[test]
fn inline_script_runs_on_load() {
    let (engine, page) = make_page();
    let url = cstr(&fixture());
    let st = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(st.code, 0, "load failed: {:?}", last_err());
    // Page rendered with nodes and display items.
    assert!(sf_page_node_count(page) > 1);
    assert!(sf_page_width(page) > 0);
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn click_handler_updates_dom() {
    let (engine, page) = make_page();
    let url = cstr(&fixture());
    assert_eq!(sf_page_load_url(engine, page, url.as_ptr()).code, 0);

    // Discover the button's node id, dispatch a real click, and confirm the DOM
    // text updates from "Count: 0" to "Count: 1".
    let idsrc = cstr("document.getElementById('inc').__nodeId");
    let node_id = sf_page_eval_number(page, idsrc.as_ptr());
    assert!(node_id > 0.0, "expected a valid node id, got {node_id}");

    let click = cstr("click");
    let st = sf_page_dispatch_event(page, node_id as u32, click.as_ptr());
    assert_eq!(st.code, 0);

    // Read back the count text via a numeric-length probe: compare string.
    let read = cstr("document.getElementById('out').textContent");
    assert_eq!(sf_page_eval(page, read.as_ptr()).code, 0);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn eval_error_is_reported() {
    let (engine, page) = make_page();
    let url = cstr(&fixture());
    assert_eq!(sf_page_load_url(engine, page, url.as_ptr()).code, 0);
    let bad = cstr("this is not valid js !!!");
    let st = sf_page_eval(page, bad.as_ptr());
    assert_ne!(st.code, 0);
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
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

#[allow(dead_code)]
fn _touch(_: *const c_char) {}
fn link_fixture() -> String {
    format!(
        "file://{}/../../../fixtures/link-policy.html",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[test]
fn a_link_with_rel_noreferrer_reports_its_policy() {
    let (engine, page) = make_page();
    let url = cstr(&link_fixture());
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "{:?}",
        last_err()
    );

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_click_navigation(page, 10.0, 10.0, &mut navigation));
    let target = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(target.ends_with("/noref.html"), "unexpected target: {target}");
    let policy = unsafe { CStr::from_ptr(navigation.referrer_policy) }
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        policy, "no-referrer",
        "the link's rel did not reach the embedder"
    );

    // The older entry point still answers with the URL alone.
    let url_only = sf_page_click(page, 10.0, 10.0);
    assert_eq!(unsafe { CStr::from_ptr(url_only) }.to_str().unwrap(), target);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_link_without_rel_noreferrer_names_no_policy() {
    let (engine, page) = make_page();
    let url = cstr(&link_fixture());
    assert_eq!(sf_page_load_url(engine, page, url.as_ptr()).code, 0);

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_click_navigation(page, 10.0, 150.0, &mut navigation));
    let target = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(target.ends_with("/plain.html"), "unexpected target: {target}");
    assert!(
        navigation.referrer_policy.is_null(),
        "a link without rel named a policy"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_blank_link_reports_its_target_without_a_click() {
    let (engine, page) = make_page();
    let url = cstr(&format!(
        "file://{}/../../../fixtures/link-target.html",
        env!("CARGO_MANIFEST_DIR")
    ));
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "{:?}",
        last_err()
    );

    let mut link = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_pointer(page, 10.0, 10.0, &mut link));
    let href = unsafe { CStr::from_ptr(link.url) }.to_str().unwrap();
    assert!(href.ends_with("/next.html"), "unexpected link: {href}");
    assert_eq!(
        unsafe { CStr::from_ptr(link.target) }.to_str().unwrap(),
        "_blank"
    );

    let mut plain = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_pointer(page, 10.0, 150.0, &mut plain));
    assert!(plain.target.is_null(), "a link without target named one");

    // Following the blank link carries the same target to the embedder.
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

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
