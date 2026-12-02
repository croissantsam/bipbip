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
//! Current honest state: the entry module is evaluated once, dynamic `import()`
//! of route chunks resolves, the router matches `/` → `/en`, and the load now
//! **completes** (status "idle") — the previous hang is fixed (a `let` for-loop
//! scope leak, plus missing Fetch `Headers`/`Response` globals). The home route's
//! server-function loader has no server to reach offline, so `activities` is
//! undefined and the ErrorBoundary paints "Something went wrong!". React #423
//! (empty SSR shell → client render) is expected. See STREAMING_HYDRATION_STATUS.md.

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

    eprintln!("location.href = {}", page.eval_for_test("location.href"));
    eprintln!("location.pathname = {}", page.eval_for_test("location.pathname"));
    eprintln!("history.state = {}", page.eval_for_test("history.state ? Object.keys(history.state).join(',') : String(history.state)"));
    eprintln!("router loc href = {}", page.eval_for_test("self.__TSR_ROUTER__?.stores?.location?.get()?.href"));
    eprintln!("router matches = {}", page.eval_for_test("(self.__TSR_ROUTER__?.stores?.matches?.get() || []).map(m => m.id + ':' + m.status + ':nf=' + m._notFound + ':err=' + (m.error?.message || m.error)).join(' | ')"));
    eprintln!("routesById = {}", page.eval_for_test("Object.keys(self.__TSR_ROUTER__?.routesById || {}).join(', ')"));
    eprintln!("routesByPath = {}", page.eval_for_test("Object.keys(self.__TSR_ROUTER__?.routesByPath || {}).join(', ')"));
    eprintln!("routeTree.children = {}", page.eval_for_test("(self.__TSR_ROUTER__?.routeTree?.children || []).map(c => c.id + ':' + c.fullPath).join(', ')"));
    eprintln!("seg.index = {}", page.eval_for_test("self.__TSR_ROUTER__?.processedTree?.segmentTree?.index?.route?.id"));
    eprintln!("getMatched('/') = {}", page.eval_for_test("JSON.stringify(self.__TSR_ROUTER__?.getMatchedRoutes('/').map(x => Array.isArray(x) ? x.map(r=>r?.id) : x?.id ?? x))"));
    // Router commit diagnostics: after the `/` route redirects to /{-$locale},
    // the router load() runs the home route's server-function loader (TanStack
    // Start RPC /_serverFn/...). The RPC now completes (status "idle") but has
    // no server to reach offline, so `activities` is undefined; the home
    // component's useQuery then throws that undefined and the ErrorBoundary
    // paints "Something went wrong!" — the honest offline result.
    eprintln!("router status = {}", page.eval_for_test("String(self.__TSR_ROUTER__?.stores?.status?.get())"));
    eprintln!("router loc href = {}", page.eval_for_test("self.__TSR_ROUTER__?.stores?.location?.get()?.href"));
    eprintln!("matchRoutes('/en') = {}", page.eval_for_test("JSON.stringify((self.__TSR_ROUTER__?.matchRoutes('/en')||[]).map(m=>({id:m.id,routeId:m.routeId})))"));
    eprintln!("home index route opts = {}", page.eval_for_test("(()=>{let r=self.__TSR_ROUTER__?.routesById?.['/{-$locale}/(home)/']; return r? Object.keys(r.options||{}).join(',') : 'MISSING'})()"));
    eprintln!("html = {}", page.eval_for_test("document.body.innerHTML"));

    // Baseline invariants.
    assert!(page.module_count() > 0, "no ES modules registered");
    assert!(report.failed.is_empty(), "module/script load failures: {:?}", report.failed);
}