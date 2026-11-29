//! Navigation test for ES modules loaded over the (mock) network.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
    }
}

#[test]
fn external_module_runs_and_imports() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><div id='a'>old</div>\
         <script type='module' src='/main.js'></script></body></html>",
    );
    // main.js is a self-contained module that mutates the DOM.
    f.route(
        "http://site.test/main.js",
        "application/javascript",
        "const val = 7; document.getElementById('a').textContent = 'v' + val;",
    );
    let (mut page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert!(report.failed.is_empty(), "failures: {:?}", report.failed);
    let out = page.eval_for_test("document.getElementById('a').textContent");
    assert_eq!(out, "v7");
}