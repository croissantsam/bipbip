//! M10: session history (back/forward) over local fixtures.

use std::ffi::CString;

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn make() -> (*mut SFEngine, *mut SFPage) {
    let ua = cstr("t");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let e = sf_engine_create(&cfg);
    let p = sf_page_create(e);
    (e, p)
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

    // Back to the first page.
    assert_eq!(sf_page_go_back(e, p).code, 0);
    assert!(!sf_page_can_go_back(p));
    assert!(sf_page_can_go_forward(p));

    // Forward again.
    assert_eq!(sf_page_go_forward(e, p).code, 0);
    assert!(sf_page_can_go_back(p));
    assert!(!sf_page_can_go_forward(p));

    sf_page_destroy(e, p);
    sf_engine_destroy(e);
}

#[test]
fn cannot_go_back_at_start() {
    let (e, p) = make();
    assert!(!sf_page_can_go_back(p));
    assert_ne!(sf_page_go_back(e, p).code, 0);
    sf_page_destroy(e, p);
    sf_engine_destroy(e);
}