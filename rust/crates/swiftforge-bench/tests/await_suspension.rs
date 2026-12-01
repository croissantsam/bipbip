//! Controlled streaming-SSR validation: `await` suspension (Phase 2 core).
//!
//! This is a dependency-free, fully offline test of the engine's async/await
//! suspension — the mechanism React 19 streaming hydration relies on when the
//! shell component suspends on the router promise. It does NOT need React or
//! any network fetch.
//!
//! Scenario (mirrors croissant's shell `Kc` → router promise):
//!   1. An async IIFE `await`s a promise resolved by `setTimeout` (tick 0).
//!   2. The page pumps the event loop (timers).
//!   3. `await` must resume with the resolved value, NOT `undefined`.
//!
//! Honest status: `await_value` busy-waits pumping timers until the promise
//! settles. If no timer ever resolves it, `await` returns `undefined` (the
//! M4 limitation — real suspension would yield to React's scheduler). This
//! test pins the positive case; the never-resolves case is the croissant
//! blocker (router promise that never resolves).
//!
//! Run: cargo test -p swiftforge-bench --test await_suspension -- --nocapture

use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

#[derive(Clone)]
struct Local;

impl Fetcher for Local {
    fn fetch(&self, url: &str, _p: RedirectPolicy) -> Result<Response, FetchError> {
        let body = match url {
            "http://local.test/" => HTML.as_bytes().to_vec(),
            _ => Vec::new(),
        };
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![("content-type".into(), "text/html".into())],
            body,
        })
    }
}

const HTML: &str = "<!DOCTYPE html><html><head><title>Await Test</title></head><body><div id='root'></div></body></html>";

#[test]
fn await_resumes_with_resolved_value() {
    let (mut page, _report) =
        navigate(&Local, "http://local.test/", Viewport { width: 800.0, height: 600.0 })
            .expect("navigate");

    // Async IIFE that awaits a setTimeout-resolved promise and stores the
    // result on window for the host to observe.
    let src = r#"
        (async () => {
            window.__awaitResult = await new Promise(resolve => {
                setTimeout(() => resolve('resolved-via-timer'), 0);
            });
        })();
    "#;
    let result = page.run_script(src).expect("script runs");
    eprintln!("run_script result (the async promise): {:?}", result);

    // Pump the event loop so the scheduled setTimeout fires and resolves the
    // promise (await_value pumps timers internally too, but pump here to be
    // explicit about the React-like scheduler flush).
    for _ in 0..10 {
        let _ = page.run_script("0");
    }

    let observed = page.eval_for_test("window.__awaitResult");
    eprintln!("window.__awaitResult = {:?}", observed);

    assert_eq!(observed, "resolved-via-timer", "await did not resume with the resolved value");
}

#[test]
fn await_never_resolves_returns_undefined() {
    let (mut page, _report) =
        navigate(&Local, "http://local.test/", Viewport { width: 800.0, height: 600.0 })
            .expect("navigate");

    // A promise that NOTHING ever resolves — await should give up and return
    // undefined (current M4 behavior; the croissant blocker).
    let src = r#"
        (async () => {
            window.__awaitNever = await new Promise(() => {});
        })();
    "#;
    let _ = page.run_script(src);
    for _ in 0..10 {
        let _ = page.run_script("0");
    }

    let observed = page.eval_for_test("window.__awaitNever");
    eprintln!("window.__awaitNever (never-resolves) = {:?}", observed);

    assert_eq!(observed, "undefined", "await on never-resolving promise should surface undefined");
}