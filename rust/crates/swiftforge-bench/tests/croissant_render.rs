//! Streaming-hydration probe for croissantlabs.com (React 19 + TanStack Start).
//!
//! This is the reproducible harness for the work in
//! `docs/plans/streaming-hydration.md`. It loads the real streaming-SSR shell
//! and its full module graph fully offline and dumps hydration diagnostics so
//! the remaining errors can be localized without patching the bundle (which
//! would shift byte offsets and make error offsets meaningless).
//!
//! Fixtures are fetched with `scripts/fetch-croissant.sh` into /tmp/croissant.
//! If they are absent the test prints a skip notice and passes, so it never
//! breaks a checkout that hasn't fetched the site.
//!
//! Current honest state: `$_TSR.hydrated = true` (Promise.prototype.finally
//! fixed the blocker), but React error #438 prevents content from painting.
//! `text_runs = 0` after hydration. Further engine gaps remain.

use std::path::Path;

use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

const DIR: &str = "/tmp/croissant";

#[derive(Clone)]
struct Local;

impl Fetcher for Local {
    fn fetch(&self, url: &str, _p: RedirectPolicy) -> Result<Response, FetchError> {
        let path = url.split("://").nth(1).and_then(|s| s.splitn(2, '/').nth(1)).unwrap_or("");
        let rel = if path.is_empty() { "index.html" } else { path };
        let rel = rel.replace("%28", "(").replace("%29", ")");
        let file = Path::new(DIR).join(&rel);
        let body = std::fs::read(&file)
            .map_err(|e| FetchError::Transport(format!("{}: {e}", file.display())))?;
        let ct = match rel.rsplit('.').next().unwrap_or("") {
            "js" => "text/javascript",
            "css" => "text/css",
            "html" => "text/html",
            _ => "application/octet-stream",
        };
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![("content-type".into(), ct.into())],
            body,
        })
    }
}

#[test]
fn croissant_streaming_hydration_probe() {
    if !Path::new(DIR).join("index.html").exists() {
        eprintln!("SKIP: {DIR}/index.html missing; run scripts/fetch-croissant.sh");
        return;
    }
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_probe)
        .unwrap()
        .join()
        .unwrap();
}

fn run_probe() {
    let (mut page, report) =
        navigate(&Local, "http://local.test/", Viewport { width: 1280.0, height: 900.0 })
            .expect("navigate");

    eprintln!("== navigation ==");
    eprintln!("failed={} scripts={} modules={}", report.failed.len(), report.scripts, page.module_count());
    for e in report.failed.iter().take(20) {
        eprintln!("  FAIL: {e}");
    }

    // Pump the event loop so React's scheduler and microtasks flush.
    for _ in 0..120 {
        let _ = page.run_script("0");
    }
    let _ = page.render();

    // Non-invasive window-state probes.
    eprintln!("== hydration state ==");
    eprintln!("typeof $_TSR      = {}", page.eval_for_test("typeof self.$_TSR"));
    eprintln!("$_TSR.hydrated    = {}", page.eval_for_test("self.$_TSR && self.$_TSR.hydrated"));
    eprintln!("$_TSR.initialized = {}", page.eval_for_test("self.$_TSR && self.$_TSR.initialized"));
    eprintln!("$_TSR.streamEnded = {}", page.eval_for_test("self.$_TSR && self.$_TSR.streamEnded"));
    eprintln!("document readyState = {}", page.eval_for_test("document.readyState"));

    // Pump more to let React finish any pending commits after hydration.
    for _ in 0..300 {
        let _ = page.run_script("0");
    }
    let _ = page.render();

    eprintln!("== paint after extra pump ==");
    eprintln!("display_items={} text_runs={}", page.display_items(), page.text_runs().len());
    let mut texts: Vec<String> = page.text_runs().iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    for t in texts.iter().take(40) {
        eprintln!("  TEXT {t:?}");
    }

    // Captured console.
    let console = page.console_output();
    eprintln!("== console ({} msgs) ==", console.len());
    for m in console.iter().take(60) {
        eprintln!("  {m}");
    }

    // Baseline invariants.
    assert!(page.module_count() > 0, "no ES modules registered");
    assert!(report.failed.is_empty(), "module/script load failures: {:?}", report.failed);
}