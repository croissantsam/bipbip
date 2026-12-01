//! Controlled streaming-SSR validation: throw-promise / resume pattern.
//!
//! React 19 Suspense works by a component throwing a Promise (thenable)
//! during render; React catches it, shows a fallback, and re-renders when the
//! promise resolves. This test simulates that protocol WITHOUT React:
//!
//!   1. Throw a Promise that resolves after a `setTimeout` tick.
//!   2. Catch it and attach a `.then()` handler.
//!   3. Pump the event loop so the timer fires and the promise resolves.
//!   4. Verify the `.then()` handler observed the resolved value.
//!
//! This is the essence of the streaming-hydration ping protocol: a suspended
//! render resumes when its promise resolves. No external assets needed.
//!
//! Run: cargo test -p swiftforge-bench --test react_suspense -- --nocapture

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

const HTML: &str = "<!DOCTYPE html><html><head><title>Suspend Test</title></head><body><div id='root'></div></body></html>";

#[test]
fn thrown_promise_resumes_after_tick() {
    let (mut page, _report) =
        navigate(&Local, "http://local.test/", Viewport { width: 800.0, height: 600.0 })
            .expect("navigate");

    // Simulate React Suspense: throw a pending promise, catch it, attach a
    // .then() handler. Pump timers so the promise resolves and the handler
    // fires — exactly what React's ping protocol does after a suspended
    // render's promise settles.
    let src = r#"
        (function() {
            try {
                throw new Promise(function(resolve) {
                    setTimeout(function() { resolve('resolved-via-suspend'); }, 0);
                });
            } catch (p) {
                p.then(function(v) { window.__suspendResult = v; });
            }
        })();
    "#;
    let result = page.run_script(src);
    eprintln!("run_script result: {:?}", result);

    // Pump the event loop (React-like scheduler flush).
    for _ in 0..10 {
        let _ = page.run_script("0");
    }

    let observed = page.eval_for_test("window.__suspendResult");
    eprintln!("window.__suspendResult = {:?}", observed);

    assert_eq!(observed, "resolved-via-suspend", "thrown promise did not resume via .then()");
}

#[test]
fn thrown_promise_can_be_awaited() {
    let (mut page, _report) =
        navigate(&Local, "http://local.test/", Viewport { width: 800.0, height: 600.0 })
            .expect("navigate");

    // Equivalent formulation using await instead of .then().
    let src = r#"
        (async function() {
            try {
                await new Promise(function(resolve) {
                    setTimeout(function() { resolve('resolved-via-await'); }, 0);
                });
            } catch (e) {
                window.__suspendAwait = 'error: ' + e;
            }
            window.__suspendAwait = window.__suspendAwait || 'done';
        })();
    "#;
    let _ = page.run_script(src);
    for _ in 0..10 {
        let _ = page.run_script("0");
    }

    let observed = page.eval_for_test("window.__suspendAwait");
    eprintln!("window.__suspendAwait = {:?}", observed);

    assert_eq!(observed, "done", "await on thrown promise did not complete");
}