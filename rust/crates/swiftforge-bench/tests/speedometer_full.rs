//! Full official Speedometer 3.1 suite through the real, unmodified
//! `resources/benchmark-runner.mjs` `BenchmarkRunner`.
//!
//! Every non-disabled suite is run in its own fresh `InteractivePage` over the
//! pristine `/tmp/speedo` mirror. Nothing is fabricated: a suite counts as OK
//! only when the runner recorded at least one test and completed, and a full
//! score is printed only when every suite completed.
//!
//! Reproduce: `cargo test -p swiftforge-bench --release --test speedometer_full -- --nocapture`.
//! One suite: `SF_SPEEDO_ONLY=TodoMVC-jQuery …`.
//!
//! Knobs: `SF_SPEEDO_ITERATIONS` (default 1), `SF_SPEEDO_STEP_BUDGET`
//! (default 20 000 000), `SF_SPEEDO_PUMP_BUDGET` (default 20 000 per
//! iteration), `SF_SPEEDO_NO_BUDGET=1` to leave the engine's defaults.

use swiftforge_net::FileFetcher;
use swiftforge_page::{load_module_graph, InteractivePage, Viewport};
use std::time::Instant;

const ROOT: &str = "/tmp/speedo";

fn driver_js(suite: &str, iterations: u32) -> String {
    format!(
        r#"
import {{ BenchmarkRunner }} from "resources/benchmark-runner.mjs";
import {{ Suites }} from "resources/tests.mjs";

globalThis.__results = null;
globalThis.__iterations = [];
globalThis.__error = null;
globalThis.__done = false;
globalThis.__phase = 'start';
const client = {{
    async didRunSuites(measuredValues) {{ globalThis.__phase = 'didRunSuites'; globalThis.__results = JSON.parse(JSON.stringify(measuredValues)); }},
    async didFinishLastIteration(metrics) {{ globalThis.__phase = 'didFinishLastIteration'; }},
    async handleError(e) {{
        globalThis.__phase = 'handleError';
        // Reading/printing a host error object can itself throw, which would
        // replace the real failure with a reporting failure.
        let text = 'unknown error';
        try {{ text = String((e && (e.message || e.name)) || e); }} catch (_) {{}}
        try {{ if (e && e.stack) globalThis.__errorStack = String(e.stack); }} catch (_) {{}}
        globalThis.__error = text;
    }},
    async didRunTest(suite, test) {{ globalThis.__phase = 'didRunTest'; }},
}};
const suites = Suites.filter((s) => s.name === {suite_json});
const runner = new BenchmarkRunner(suites, client);

// Capture the timed path exactly where the official runner records it.
const origRecord = runner._recordTestResults.bind(runner);
runner._recordTestResults = async function (suite, test, syncTime, asyncTime) {{
    globalThis.__phase = 'record ' + test.name;
    globalThis.__iterations.push({{
        suite: suite.name, test: test.name,
        sync: syncTime, asyncTime: asyncTime, total: syncTime + asyncTime,
    }});
    return origRecord(suite, test, syncTime, asyncTime);
}};

try {{
    await runner.runMultipleIterations({iterations});
    globalThis.__done = true;
}} catch (e) {{
    globalThis.__error = String(e && e.message ? e.message : e);
}}
"#,
        suite_json = format!("\"{}\"", suite),
        iterations = iterations,
    )
}

#[derive(Clone)]
struct SuiteReport {
    name: String,
    ok: bool,
    total: Option<f64>,
    tests: usize,
    error: String,
    elapsed: f64,
}

fn enabled_suites(fetcher: &FileFetcher) -> Vec<String> {
    let vp = Viewport {
        width: 850.0,
        height: 650.0,
    };
    let mut page = InteractivePage::new("<!DOCTYPE html><html><body></body></html>", vp);
    page.set_mirror_root(ROOT);
    load_module_graph(&mut page, fetcher, "resources/tests.mjs", "").expect("load tests.mjs");
    page.register_module(
        "__suite_list.mjs",
        "import { Suites } from \"resources/tests.mjs\"; \
         globalThis.__suite_names = JSON.stringify(Suites.filter((s) => !s.disabled).map((s) => s.name));",
    );
    page.run_module("__suite_list.mjs").expect("list suites");
    let json = page.eval_for_test("globalThis.__suite_names");
    let names: Vec<String> = serde_json::from_str(&json).expect("suite list JSON");
    names
}

fn run_suite(fetcher: &FileFetcher, name: &str, iterations: u32) -> SuiteReport {
    let started = Instant::now();
    let vp = Viewport {
        width: 850.0,
        height: 650.0,
    };
    let mut page = InteractivePage::new("<!DOCTYPE html><html><body></body></html>", vp);
    page.set_mirror_root(ROOT);
    let result = (|| -> Result<(), String> {
        load_module_graph(&mut page, fetcher, "resources/benchmark-runner.mjs", "")?;
        load_module_graph(&mut page, fetcher, "resources/tests.mjs", "")?;
        let module = format!("__full_suite_{}.mjs", name.replace(['-', '.'], "_"));
        let source = driver_js(name, iterations);
        if std::env::var("SF_DUMP_DRIVER").is_ok() {
            let _ = std::fs::write(
                format!("/tmp/driver_{}.mjs", name.replace(['-', '.'], "_")),
                &source,
            );
        }
        page.register_module(&module, &source);
        let no_budget = std::env::var("SF_SPEEDO_NO_BUDGET").is_ok();
        // Steps are counted over the whole run. A React-Complex-DOM pass (100
        // adds, a toggle-all and 100 toggles, ~1170 ms) needs about 60M, so the
        // default leaves room instead of cutting a working run short.
        let step_budget: u64 = std::env::var("SF_SPEEDO_STEP_BUDGET")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(200_000_000);
        if !no_budget {
            page.set_step_budget(step_budget);
        }
        let pump_budget: u64 = std::env::var("SF_SPEEDO_PUMP_BUDGET")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20_000 * iterations as u64);
        if !no_budget {
            page.set_pump_budget(pump_budget);
        }
        page.run_module(&module).map(|_| ())
    })();
    let module_error = result.err().map(|e| e.to_string()).unwrap_or_default();
    let done = page.eval_for_test("globalThis.__done ? '1' : '0'");
    let error = page.eval_for_test("globalThis.__error ? globalThis.__error : ''");
    let results = page.eval_for_test("JSON.stringify(globalThis.__results)");
    let iterations_json = page.eval_for_test("JSON.stringify(globalThis.__iterations)");
    let child_errors = page.eval_for_test("JSON.stringify(globalThis.__childErrors || [])");
    let mut error = if error.is_empty() { module_error } else { error };
    if page.pump_exhausted() && error.is_empty() {
        error = format!("event-loop budget exhausted ({} pumps)", 20_000 * iterations as u64);
    }
    let child: Vec<String> = serde_json::from_str(&child_errors).unwrap_or_default();
    if !child.is_empty() {
        let detail = child.iter().take(3).cloned().collect::<Vec<_>>().join(" | ");
        if error.is_empty() {
            error = format!("child script errors: {detail}");
        } else {
            error.push_str(&format!(" [child: {detail}]"));
        }
    }
    let mut total = None;
    if results != "null" {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&results) {
            total = v["tests"][name]["total"].as_f64();
        }
    }
    // Per-test split, for profiling a suite whose total is suspicious
    // (`SF_SPEEDO_TIMES=1`). It reports the runner's own numbers, nothing new.
    if std::env::var("SF_SPEEDO_TIMES").is_ok() {
        if let Ok(serde_json::Value::Array(rows)) =
            serde_json::from_str::<serde_json::Value>(&iterations_json)
        {
            for row in rows {
                eprintln!(
                    "  step {:<24} sync={:>12.3} ms async={:>10.3} ms total={:>12.3} ms",
                    row["test"].as_str().unwrap_or("?"),
                    row["sync"].as_f64().unwrap_or(f64::NAN),
                    row["asyncTime"].as_f64().unwrap_or(f64::NAN),
                    row["total"].as_f64().unwrap_or(f64::NAN),
                );
            }
        }
    }
    let tests: usize = serde_json::from_str::<serde_json::Value>(&iterations_json)
        .ok()
        .and_then(|v| v.as_array().map(|a| a.len()))
        .unwrap_or(0);
    // The official runner calls `didRunSuites` from `_finishRunAllSuites` even
    // when a suite threw, so an empty measurement set with no error text is a
    // failure, not a pass: a suite that recorded no test is never a result.
    if tests == 0 && error.is_empty() {
        error = "no test recorded (runner finished with empty measurements)".to_string();
    }
    let ok = done == "1" && error.is_empty();
    let console = page.console_output();
    if !ok {
        eprintln!("  phase[{name}]: {}", page.eval_for_test("globalThis.__phase || ''"));
        for line in console.iter().rev().take(20).rev() {
            eprintln!("  console[{name}]: {line}");
        }
    }
    SuiteReport {
        name: name.to_string(),
        ok,
        total,
        tests,
        error,
        elapsed: started.elapsed().as_secs_f64() * 1000.0,
    }
}

#[test]
fn full_official_suite() {
    // The official suite mirror is not part of the repository. Skip (and say
    // so) instead of failing a checkout that has not mirrored Speedometer 3.1
    // into /tmp/speedo.
    if !std::path::Path::new(ROOT)
        .join("resources/benchmark-runner.mjs")
        .exists()
    {
        eprintln!("SKIP: mirror root {ROOT} missing (mirror Speedometer 3.1 there to run this test)");
        return;
    }
    let iterations: u32 = std::env::var("SF_SPEEDO_ITERATIONS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let fetcher = FileFetcher::new(ROOT);
    let mut suites = enabled_suites(&fetcher);
    if let Ok(only) = std::env::var("SF_SPEEDO_ONLY") {
        suites.retain(|s| s == &only);
    }
    assert!(!suites.is_empty(), "no enabled suites discovered");
    // A mirror with the harness but without the suite payload reports every
    // suite as an instant failure with no error message. Say what is missing
    // instead: that is a mirror gap, not an engine result.
    let root = std::path::Path::new(ROOT);
    for name in &suites {
        if let Some(missing) = swiftforge_bench::missing_suite_document(root, Some(name)) {
            eprintln!(
                "SKIP: suite document {} missing (mirror Speedometer 3.1 with its resources/ payload into {ROOT}; {name} cannot run)",
                missing.display()
            );
            return;
        }
    }
    println!("Official Speedometer 3.1: {} non-disabled suites, {iterations} iteration(s)", suites.len());
    println!("Build: SwiftForge 0.1.0 (cargo test release profile); runner: unmodified /tmp/speedo");
    println!("Host: {}, {} CPUs", std::env::consts::OS, std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));

    let mut reports = Vec::new();
    for (i, name) in suites.iter().enumerate() {
        eprintln!("[{}/{}] starting {} ...", i + 1, suites.len(), name);
        let report = run_suite(&fetcher, name, iterations);
        if report.ok {
            println!(
                "[{}/{}] OK   {:<42} total={:>10.3} ms  tests={}  wall={:.1} ms",
                i + 1, suites.len(), name,
                report.total.unwrap_or(f64::NAN), report.tests, report.elapsed
            );
        } else {
            println!(
                "[{}/{}] FAIL {:<42} tests={} wall={:.1} ms error={}",
                i + 1, suites.len(), name, report.tests, report.elapsed, report.error
            );
        }
        reports.push(report);
    }

    let failures: Vec<&SuiteReport> = reports.iter().filter(|r| !r.ok).collect();
    if !failures.is_empty() {
        println!("\n{} suite(s) failed; NO FULL SCORE is claimed:", failures.len());
        for r in &failures {
            println!("  {}: {}", r.name, r.error);
        }
        // This is a reporting test: failures are recorded, never fabricated
        // into a score, and never turned into a hang.
        return;
    }

    let totals: Vec<f64> = reports
        .iter()
        .map(|r| r.total.expect("completed suite total"))
        .collect();
    assert!(totals.iter().all(|t| t.is_finite() && *t > 0.0), "non-finite suite total");
    let product: f64 = totals.iter().product();
    let geomean = product.powf(1.0 / totals.len() as f64);
    let score = 1000.0 / geomean;
    let mean = totals.iter().sum::<f64>() / totals.len() as f64;
    let min = totals.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = totals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let stdev = (totals.iter().map(|t| (t - mean).powi(2)).sum::<f64>() / totals.len() as f64).sqrt();
    println!("\n=== OFFICIAL SPEEDOMETER 3.1 SCORE ===");
    println!("suite totals (ms): {}", totals.iter().map(|t| format!("{t:.3}")).collect::<Vec<_>>().join(", "));
    println!("geomean(suite totals) = {geomean:.3} ms; score = 1000 / geomean = {score:.3} Speedometer units");
    println!("dispersion: n={} min={min:.3} max={max:.3} mean={mean:.3} stdev={stdev:.3} CV={:.1}%", totals.len(), 100.0 * stdev / mean);
    println!("Methodology: exactly benchmark-runner.mjs _finalize/_recordTestResults — each suite total is the sum of its subtests' Sync+Async times; geomean of suite totals; geomeanToScore = 1000 / geomean. Lower ms is faster.");
    assert!(score.is_finite() && score > 0.0);
}
