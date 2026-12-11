//! A page's own `fetch` does not hold its script (ADR 0056, step 2).
//!
//! The load path gives the page the broker as a `Send + Sync` dispatch, so the
//! request runs on a worker and the statement after `fetch` is already done
//! when the answer lands. Without the dispatch the whole script would wait.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

fn viewport() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
    }
}

/// A fetcher whose `/data` answer is slow, so the script's next statement can
/// only run first if `fetch` left the interpreter.
#[derive(Clone)]
struct SlowData {
    started: Arc<AtomicUsize>,
}

impl Fetcher for SlowData {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let body = if req.url.ends_with("/data") {
            std::thread::sleep(Duration::from_millis(800));
            b"answer".to_vec()
        } else {
            b"<html><body><script>\
              window.trace = '';\
              fetch('/data').then(function () { window.trace += 'answer'; });\
              window.trace += 'after';\
              </script></body></html>"
                .to_vec()
        };
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body,
        })
    }
}

#[test]
fn a_statement_after_fetch_runs_before_the_answer_on_the_load_path() {
    let fetcher = SlowData {
        started: Arc::new(AtomicUsize::new(0)),
    };
    let (mut page, report) = navigate(&fetcher, "http://site.test/", viewport())
        .expect("the page loads without its fetch answer");
    assert!(report.failed.is_empty(), "failures: {:?}", report.failed);

    assert_eq!(
        page.eval_for_test("window.trace"),
        "after",
        "the statement after fetch ran before the answer"
    );

    // The answer still arrives: the page's pump settles it at a later task.
    let deadline = Instant::now() + Duration::from_secs(5);
    while page.eval_for_test("window.trace") != "afteranswer" {
        assert!(
            Instant::now() < deadline,
            "the answer never settled the promise"
        );
        std::thread::sleep(Duration::from_millis(20));
        let _ = page.eval_for_test("0");
    }
}
