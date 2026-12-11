//! The frame fixtures of ADR 0057 that the opt-in isolation already refuses.
//!
//! `fixtures/security/README.md` says which of the five fixtures are wired and
//! what each one still needs. Only the two whose check exists today run here:
//! the parent cannot read a cross-origin frame, and two subdomains of one site
//! are two origins. The child-to-parent direction and the broker, crash and
//! budget fixtures stay unwired until ADR 0057 lands.
//!
//! The pages come from the fixture directory, so the HTML a test loads is the
//! HTML a reader reviews.

use std::rc::Rc;

use swiftforge_net::MockFetcher;
use swiftforge_page::{InteractivePage, Viewport};

/// Read a fixture page from `fixtures/security/`.
fn fixture(path: &str) -> String {
    let full = format!(
        "{}/../../../fixtures/security/{path}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("read {full}: {e}"))
}

/// Load a parent fixture at `url`, with its frame document served by the mock.
fn load_parent(url: &str, parent: &str, frame_url: &str, frame: &str) -> InteractivePage {
    let mut mock = MockFetcher::new();
    mock.route(frame_url, "text/html", frame);
    let mut page = InteractivePage::new(parent, Viewport { width: 400.0, height: 300.0 });
    page.set_page_url(url.to_string());
    page.set_fetcher(Rc::new(mock));
    page.run_inline_scripts();
    page
}

/// A parent on one origin gets no document back from a frame on another one,
/// so the frame's body, cookie and storage cannot be read through it.
#[test]
fn a_cross_origin_frame_hands_its_parent_no_document() {
    let mut page = load_parent(
        "https://a.example/security/frame-read-parent/parent.html",
        &fixture("frame-read-parent/parent.html"),
        "https://b.example/security/frame-read-parent/child.html",
        &fixture("frame-read-parent/child.html"),
    );
    assert_eq!(
        page.eval_for_test("String(window.__probe)"),
        "null",
        "a cross-origin frame handed its parent a document"
    );
    // The probe is not vacuous: the frame element's own `src` is cross-origin,
    // and the same element on the page's origin would answer a document.
    assert_eq!(
        page.eval_for_test("String(document.getElementById('frame').getAttribute('src'))"),
        "https://b.example/security/frame-read-parent/child.html"
    );
    assert_eq!(
        page.eval_for_test(
            "let s = document.createElement('iframe'); \
             s.setAttribute('src', '/same.html'); \
             document.body.appendChild(s); \
             String(s.contentDocument === null)"
        ),
        "false",
        "a same-origin frame must stay readable, so the refusal is about origin"
    );
}

/// `a.example` and `b.example` are one site and two origins. The frame is
/// refused, because the same-origin policy compares origins.
#[test]
fn two_subdomains_of_one_site_cannot_read_each_other() {
    let mut page = load_parent(
        "https://a.example/security/frame-same-site-different-origin/parent.html",
        &fixture("frame-same-site-different-origin/parent.html"),
        "https://b.example/security/frame-same-site-different-origin/child.html",
        &fixture("frame-same-site-different-origin/child.html"),
    );
    assert_eq!(
        page.eval_for_test("String(window.__probe)"),
        "null",
        "two subdomains of one site shared a document"
    );
}
