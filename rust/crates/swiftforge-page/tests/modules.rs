//! Navigation test for ES modules loaded over the (mock) network.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{FetchError, FetchRequest, Fetcher, MockFetcher, RedirectPolicy, Response};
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

/// A fetcher that answers from a table, sleeps for every module, and counts how
/// many requests are on the wire at the same time.
#[derive(Clone)]
struct Slow {
    routes: Arc<BTreeMap<String, (String, Vec<u8>)>>,
    delay: Duration,
    in_flight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

impl Slow {
    fn new(delay_ms: u64) -> Self {
        Slow {
            routes: Arc::new(BTreeMap::new()),
            delay: Duration::from_millis(delay_ms),
            in_flight: Arc::new(AtomicUsize::new(0)),
            peak: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn route(mut self, url: &str, content_type: &str, body: &str) -> Self {
        let mut routes = (*self.routes).clone();
        routes.insert(
            url.to_string(),
            (content_type.to_string(), body.as_bytes().to_vec()),
        );
        self.routes = Arc::new(routes);
        self
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl Fetcher for Slow {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        let (content_type, body) = self
            .routes
            .get(&req.url)
            .cloned()
            .ok_or_else(|| FetchError::BadUrl(req.url.clone()))?;
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), content_type)],
            body,
        })
    }
}

/// Two module scripts of one document leave together, and still run in the
/// document's order when the second answer arrives first (ADR 0056 D4).
#[test]
fn the_documents_module_scripts_go_out_together() {
    let f = Slow::new(150)
        .route(
            "http://site.test/",
            "text/html",
            "<html><body><div id='a'></div>\
             <script type='module' src='/one.js'></script>\
             <script type='module' src='/two.js'></script></body></html>",
        )
        .route(
            "http://site.test/one.js",
            "application/javascript",
            "document.getElementById('a').textContent += '1';",
        )
        .route(
            "http://site.test/two.js",
            "application/javascript",
            "document.getElementById('a').textContent += '2';",
        );
    let (mut page, report) = navigate(&f, "http://site.test/", vp()).unwrap();

    assert!(report.failed.is_empty(), "failures: {:?}", report.failed);
    assert_eq!(
        f.peak(),
        2,
        "the two module scripts must be on the wire at the same time"
    );
    let out = page.eval_for_test("document.getElementById('a').textContent");
    assert_eq!(out, "12", "modules run in document order");
}

/// A module's own imports leave as one batch once its source is known, so the
/// interpreter does not fetch them one at a time while it evaluates.
#[test]
fn a_modules_imports_are_fetched_together() {
    let f = Slow::new(150)
        .route(
            "http://site.test/",
            "text/html",
            "<html><body><div id='a'></div>\
             <script type='module' src='/main.js'></script></body></html>",
        )
        .route(
            "http://site.test/main.js",
            "application/javascript",
            "import './one.js'; import './two.js';\
             document.getElementById('a').textContent = 'done';",
        )
        .route(
            "http://site.test/one.js",
            "application/javascript",
            "window.one = 'yes';",
        )
        .route(
            "http://site.test/two.js",
            "application/javascript",
            "window.two = 'yes';",
        );
    let (mut page, report) = navigate(&f, "http://site.test/", vp()).unwrap();

    assert!(report.failed.is_empty(), "failures: {:?}", report.failed);
    assert_eq!(
        f.peak(),
        2,
        "both imports of one module must be on the wire at the same time"
    );
    assert_eq!(
        page.eval_for_test("window.one + window.two"),
        "yesyes",
        "both imports ran"
    );
    assert_eq!(page.eval_for_test("document.getElementById('a').textContent"), "done");
}