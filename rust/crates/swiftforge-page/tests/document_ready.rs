//! `DOMContentLoaded` reaches a document after its module scripts have run, and
//! only once. Speedometer 3.1 adds the Start Test click handler inside a module's
//! `DOMContentLoaded` listener; without the event the button does nothing.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
    }
}

fn page_with_module(boot: &str) -> MockFetcher {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><button id='b'>old</button>\
         <script type='module' src='/main.js'></script></body></html>",
    );
    f.route("http://site.test/main.js", "application/javascript", boot);
    f
}

#[test]
fn a_module_registered_document_ready_handler_runs() {
    let f = page_with_module(
        "window.addEventListener('DOMContentLoaded', () => { \
           globalThis.__ready = (globalThis.__ready || 0) + 1; \
           document.getElementById('b').textContent = 'started'; });",
    );
    let (mut page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert!(report.failed.is_empty(), "failures: {:?}", report.failed);
    assert_eq!(
        page.eval_for_test("String(globalThis.__ready)"),
        "1",
        "the module ran, so its deferred DOMContentLoaded listener must run"
    );
    assert_eq!(
        page.eval_for_test("document.getElementById('b').textContent"),
        "started"
    );
}

#[test]
fn a_second_load_event_request_does_not_run_the_handler_again() {
    let f = page_with_module(
        "window.addEventListener('DOMContentLoaded', () => { \
           globalThis.__ready = (globalThis.__ready || 0) + 1; });",
    );
    let (mut page, _report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert!(!page.fire_load_events_once(), "the events already fired");
    assert_eq!(page.eval_for_test("String(globalThis.__ready)"), "1");
}

#[test]
fn a_handler_registered_by_a_classic_script_also_runs() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><div id='a'>old</div>\
         <script>window.addEventListener('DOMContentLoaded', () => { \
           document.getElementById('a').textContent = 'ready'; });</script></body></html>",
    );
    let (mut page, _report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert_eq!(page.eval_for_test("document.getElementById('a').textContent"), "ready");
}
