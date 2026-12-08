//! Integration test: drive the REAL official Speedometer 3.1
//! `resources/benchmark-runner.mjs` `BenchmarkRunner` through one real suite
//! (`TodoMVC-JavaScript-ES5` from `resources/tests.mjs`), including
//! `_appendFrame`, `_prepareSuite`, the rAF/timer/suspension iteration path,
//! and `_recordTestResults`. Prints the real per-iteration milliseconds
//! measured by the harness. No benchmark special-casing; /tmp/speedo is
//! read-only.

use swiftforge_net::FileFetcher;
use swiftforge_page::{load_module_graph, InteractivePage, Viewport};

const ROOT: &str = "/tmp/speedo";
const SUITE: &str = "TodoMVC-JavaScript-ES5";

fn driver_js() -> String {
    format!(
        r#"
import {{ BenchmarkRunner }} from "resources/benchmark-runner.mjs";
import {{ Suites }} from "resources/tests.mjs";

globalThis.__results = null;
globalThis.__iterations = [];
globalThis.__error = null;
globalThis.__done = false;

const client = {{
    async didRunSuites(measuredValues) {{
        globalThis.__results = JSON.parse(JSON.stringify(measuredValues));
    }},
    async didFinishLastIteration(metrics) {{ globalThis.__metricsCount = Object.keys(metrics || {{}}).length; }},
    async handleError(e) {{ globalThis.__error = String(e && e.message ? e.message : e); }},
    async didRunTest(suite, test) {{ globalThis.__lastTest = suite.name + "." + test.name; }},
}};

globalThis.__client = client;
const suites = Suites.filter((s) => s.name === {suite_json});
const runner = new BenchmarkRunner(suites, client);

// Capture the timed path exactly where the official runner records it.
const origRecord = runner._recordTestResults.bind(runner);
runner._recordTestResults = async function (suite, test, syncTime, asyncTime) {{
    globalThis.__iterations.push({{
        suite: suite.name, test: test.name,
        sync: syncTime, asyncTime: asyncTime, total: syncTime + asyncTime,
    }});
    return origRecord(suite, test, syncTime, asyncTime);
}};

await runner.runMultipleIterations(1);
globalThis.__done = true;
"#,
        suite_json = format!("\"{}\"", SUITE)
    )
}

#[test]
fn real_benchmark_runner_one_suite() {
    let root = ROOT;
    // The official suite mirror is not part of the repository. Skip (and say
    // so) instead of failing a checkout that has not mirrored Speedometer 3.1
    // into /tmp/speedo.
    if !std::path::Path::new(root)
        .join("resources/benchmark-runner.mjs")
        .exists()
    {
        eprintln!("SKIP: mirror root {root} missing (mirror Speedometer 3.1 there to run this test)");
        return;
    }
    // The harness alone is not a benchmark: without the suite document the
    // runner still walks its steps and reports timings for a page that never
    // loaded, so refuse to print a number instead of measuring nothing.
    if let Some(missing) =
        swiftforge_bench::missing_suite_document(std::path::Path::new(root), Some(SUITE))
    {
        eprintln!(
            "SKIP: suite document {} missing (mirror Speedometer 3.1 with its resources/ payload into {root} to measure {SUITE})",
            missing.display()
        );
        return;
    }

    let fetcher = FileFetcher::new(root);
    let vp = Viewport {
        width: 800.0,
        height: 600.0,
    };
    let mut page = InteractivePage::new(
        "<!DOCTYPE html><html><head></head><body></body></html>",
        vp,
    );
    page.set_mirror_root(root);

    load_module_graph(&mut page, &fetcher, "resources/benchmark-runner.mjs", "")
        .expect("load benchmark-runner.mjs");
    load_module_graph(&mut page, &fetcher, "resources/tests.mjs", "").expect("load tests.mjs");

    page.register_module("__driver.mjs", &driver_js());
    let run = page.run_module("__driver.mjs");
    let done = page.eval_for_test("globalThis.__done ? '1' : '0'");
    let err = page.eval_for_test("globalThis.__error ? globalThis.__error : ''");
    let results = page.eval_for_test("JSON.stringify(globalThis.__results)");
    let iterations = page.eval_for_test("JSON.stringify(globalThis.__iterations)");
    let last_test = page.eval_for_test("globalThis.__lastTest || 'NONE'");

    // Surface a module-eval error rather than letting a later assert hide it.
    if let Err(e) = &run {
        panic!("driver module evaluation failed: {e}");
    }
    assert!(err.is_empty(), "runner error: {err}");
    assert_eq!(done, "1", "runMultipleIterations did not complete; error={err}");
    assert!(results != "null", "no measured values; results={results}");
    assert!(
        iterations != "[]",
        "no per-iteration timings recorded; iterations={iterations}"
    );
    assert_ne!(last_test, "NONE", "no test finished");

    // Real per-iteration numbers, straight from the official runner.
    let parsed: serde_json::Value = serde_json::from_str(&iterations).expect("iterations JSON");
    let items = parsed.as_array().expect("iterations array");
    assert_eq!(items.len(), 3, "expected 3 real TodoMVC ES5 tests");
    for item in items {
        let total = item["total"].as_f64().expect("total ms");
        let sync = item["sync"].as_f64().expect("sync ms");
        let async_ms = item["asyncTime"].as_f64().expect("async ms");
        assert!(sync > 0.0 && total.is_finite() && total > 0.0, "bad timing: {item}");
        assert!((sync + async_ms - total).abs() < 1e-6, "total mismatch: {item}");
        println!(
            "{}.{}: Sync={:.3} ms  Async={:.3} ms  total={:.3} ms",
            item["suite"].as_str().unwrap_or("?"),
            item["test"].as_str().unwrap_or("?"),
            sync,
            async_ms,
            total
        );
    }

    // Official score: geometric mean of per-subtest totals, then
    // `geomeanToScore(geomean) = 1000 / geomean` (Speedometer units), exactly
    // as computed by the unmodified `_finalize` in benchmark-runner.mjs.
    let result_json: serde_json::Value = serde_json::from_str(&results).expect("results JSON");
    let suite_total = result_json["tests"][SUITE]["total"]
        .as_f64()
        .expect("suite total");
    let geomean = result_json["geomean"].as_f64().expect("geomean");
    let score = result_json["score"].as_f64().expect("score");
    assert!(geomean.is_finite() && geomean > 0.0);
    assert!(score.is_finite() && score > 0.0);
    assert!((1000.0 / geomean - score).abs() < 1e-6, "score formula mismatch");
    assert!((geomean - suite_total).abs() < 1e-6, "one-suite geomean mismatch");
    let sub_total: f64 = items
        .iter()
        .map(|i| i["total"].as_f64().unwrap())
        .product();
    let sub_geomean = sub_total.powf(1.0 / items.len() as f64);
    println!(
        "=== {SUITE}: suite total (sum of subtests) = {:.3} ms; official geomean(suite totals) = {:.3} ms; official score = {:.3} (1000 / geomean); diagnostic geomean(per-subtest totals) = {:.3} ms ===",
        suite_total, geomean, score, sub_geomean
    );
    println!(
        "Methodology: unmodified benchmark-runner.mjs _finalize multiplies per-suite totals (each a sum of that suite's Sync+Async subtest times), raises to 1/nSuites, and geomeanToScore = 1000 / geomean; lower ms is faster."
    );
}
