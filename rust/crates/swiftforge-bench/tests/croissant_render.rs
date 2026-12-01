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
//! Current honest state (see the plan): the page loads with `failed=0`, React
//! mounts (`hydrateRoot`), the scheduler runs, but nothing commits — the shell
//! component never renders, so `window.$_TSR.hydrated` stays undefined. The
//! assertions below pin that reproducible baseline; full-render assertions get
//! tightened as Phases 1–3 land (Phase 4 of the plan).

use std::path::Path;

use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

const DIR: &str = "/tmp/croissant";

#[derive(Clone)]
struct Local;

impl Fetcher for Local {
    fn fetch(&self, url: &str, _p: RedirectPolicy) -> Result<Response, FetchError> {
        // Map http://local.test/<path> -> /tmp/croissant/<path>.
        let path = url.split("://").nth(1).and_then(|s| s.splitn(2, '/').nth(1)).unwrap_or("");
        let rel = if path.is_empty() { "index.html" } else { path };
        // Route-group chunks arrive percent-encoded (e.g. %28home%29); decode.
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
    // The minified bundle has deeply nested expressions; run on a thread with a
    // large stack so the recursive evaluator doesn't overflow the default.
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

    // Pump the event loop so React's scheduler (setTimeout / MessageChannel)
    // and any microtasks flush.
    for _ in 0..120 {
        let _ = page.run_script("0");
    }
    let _ = page.render();

    // Non-invasive window-state probes (no bundle patching → offsets stay valid).
    eprintln!("== hydration state ==");
    eprintln!("typeof $_TSR      = {}", page.eval_for_test("typeof self.$_TSR"));
    eprintln!("$_TSR.hydrated    = {}", page.eval_for_test("self.$_TSR && self.$_TSR.hydrated"));
    eprintln!("$_TSR.initialized = {}", page.eval_for_test("self.$_TSR && self.$_TSR.initialized"));
    eprintln!("$R.tsr length     = {}", page.eval_for_test("self.$R && self.$R.tsr && self.$R.tsr.length"));
    eprintln!("document readyState = {}", page.eval_for_test("document.readyState"));
    eprintln!("typeof ka         = {}", page.eval_for_test("typeof ka"));
    eprintln!("$_TSR.router      = {}", page.eval_for_test("typeof self.$_TSR && typeof self.$_TSR.router"));
    eprintln!("manifest.keys     = {}", page.eval_for_test("self.$_TSR && self.$_TSR.router && self.$_TSR.router.manifest && Object.keys(self.$_TSR.router.manifest).join(',')"));
    eprintln!("manifest.routes   = {}", page.eval_for_test("self.$_TSR && self.$_TSR.router && self.$_TSR.router.manifest && typeof self.$_TSR.router.manifest.routes"));
    eprintln!("manifest.preloads = {}", page.eval_for_test("self.$_TSR && self.$_TSR.router && self.$_TSR.router.manifest && typeof self.$_TSR.router.manifest.preloads"));
    eprintln!("manifest.scripts  = {}", page.eval_for_test("self.$_TSR && self.$_TSR.router && self.$_TSR.router.manifest && typeof self.$_TSR.router.manifest.scripts"));
    eprintln!("initialized       = {}", page.eval_for_test("self.$_TSR && self.$_TSR.initialized"));
    eprintln!("streamEnded       = {}", page.eval_for_test("self.$_TSR && self.$_TSR.streamEnded"));
    eprintln!("window.Gc         = {}", page.eval_for_test("typeof window.Gc"));
    eprintln!("window.Wc         = {}", page.eval_for_test("typeof window.Wc"));
    eprintln!("window.Hc         = {}", page.eval_for_test("typeof window.Hc"));
    eprintln!("Wc() returns      = {}", page.eval_for_test("typeof window.Wc && typeof window.Wc()"));
    eprintln!("ka() direct       = {}", page.eval_for_test("typeof ka && ka(), \"ka-called\""));
    eprintln!("after Wc(), hydrated = {}", page.eval_for_test("typeof window.Wc && window.Wc(), self.$_TSR && self.$_TSR.hydrated"));


    // Captured console (log/error/warn/info/debug). React reports caught render
    // errors via console.error, so this is where the remaining hydration
    // failures surface — without any bundle patching.
    let console = page.console_output();
    eprintln!("== console ({} msgs) ==", console.len());
    for m in console.iter().take(60) {
        eprintln!("  {m}");
    }

    eprintln!("== paint ==");
    eprintln!("display_items={} text_runs={}", page.display_items(), page.text_runs().len());
    let mut texts: Vec<String> = page.text_runs().iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    for t in texts.iter().take(40) {
        eprintln!("  TEXT {t:?}");
    }

    // Baseline invariants that must hold today (tighten per plan Phase 4).
    assert!(page.module_count() > 0, "no ES modules registered");
    assert!(report.failed.is_empty(), "module/script load failures: {:?}", report.failed);
}