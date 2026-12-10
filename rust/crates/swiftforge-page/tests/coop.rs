//! Cross-origin isolation: the two headers together decide it, and only an
//! isolated document gets a `SharedArrayBuffer`.
//!
//! Why this exists: `SharedArrayBuffer` is a powerful primitive (shared memory
//! between agents), and a browser exposes it only when the document promises not
//! to be embedded and not to embed anything that is not itself isolated
//! (`Cross-Origin-Opener-Policy: same-origin` plus
//! `Cross-Origin-Embedder-Policy: require-corp`). A page can test exactly two
//! things, so the test pins both: `crossOriginIsolated` and whether the
//! constructor exists at all.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};

const PAGE: &str = "<html><body><script>\
    var out = [String(crossOriginIsolated), typeof SharedArrayBuffer];\
    try { new SharedArrayBuffer(8); out.push('built'); }\
    catch (e) { out.push('refused'); }\
    document.body.setAttribute('data-out', out.join('|'));\
    </script></body></html>";

fn vp() -> Viewport {
    Viewport {
        width: 400.0,
        height: 300.0,
    }
}

/// Load `PAGE` from `url` with `headers` on the document response.
fn load(url: &str, headers: &[(&str, &str)]) -> InteractivePage {
    let mut fetcher = MockFetcher::new();
    fetcher.route_with_headers(url, "text/html", PAGE, headers);
    let (mut page, report) = navigate(&fetcher, url, vp()).expect("the document loads");
    assert!(report.failed.is_empty(), "unexpected failures: {:?}", report.failed);
    page.run_inline_scripts();
    page.run_inline_scripts();
    page
}

fn answer(page: &mut InteractivePage) -> String {
    page.run_script("document.body.getAttribute('data-out')")
        .expect("read the answer")
        .to_string()
}

#[test]
fn a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not() {
    let url = "https://isolated.example/page.html";
    let mut isolated = load(
        url,
        &[
            ("cross-origin-opener-policy", "same-origin"),
            ("cross-origin-embedder-policy", "require-corp"),
        ],
    );
    assert!(
        isolated.is_cross_origin_isolated(),
        "both headers must make the document isolated"
    );
    assert_eq!(
        answer(&mut isolated),
        "true|function|built",
        "an isolated document both reports isolation and can share memory"
    );

    let url = "https://plain.example/page.html";
    let mut plain = load(url, &[]);
    assert!(!plain.is_cross_origin_isolated());
    assert_eq!(
        answer(&mut plain),
        "false|undefined|refused",
        "a document with no headers must have neither isolation nor the constructor"
    );
}

#[test]
fn one_header_alone_is_not_isolation() {
    // COOP without COEP: the document may still be framed by, or embed, a
    // document that is not isolated, so the promise is not kept.
    let url = "https://half.example/page.html";
    let mut page = load(
        url,
        &[("cross-origin-opener-policy", "same-origin")],
    );
    assert!(!page.is_cross_origin_isolated());
    assert_eq!(answer(&mut page), "false|undefined|refused");

    let url = "https://half2.example/page.html";
    let mut page = load(
        url,
        &[("cross-origin-embedder-policy", "require-corp")],
    );
    assert!(!page.is_cross_origin_isolated());
    assert_eq!(answer(&mut page), "false|undefined|refused");
}
