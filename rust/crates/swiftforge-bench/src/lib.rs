//! Benchmark harness placeholder. The real microbenchmarks live in `benches/`.
//! The M7 baseline runner is `src/bin/speedometer.rs`.

pub fn placeholder() {}

mod reporting;
pub use reporting::{expected_steps, suite_verdict, SuiteReport, Verdict};
/// The suite documents a Speedometer mirror must hold, read straight out of the
/// official `resources/tests.mjs`: `(suite name, url relative to `resources/`)`.
///
/// The runner builds its frame URL as `resources/${suite.url}`, and the payload
/// (the TodoMVC apps, the editors, the charts) lives under `resources/` in the
/// release package. A mirror that only has the harness from the git repository
/// has the runner but nothing to run.
pub fn suite_urls(tests_mjs: &str) -> Vec<(String, String)> {
    let mut suites = Vec::new();
    let mut rest = tests_mjs;
    while let Some(found) = rest.find("name: \"") {
        rest = &rest[found + "name: \"".len()..];
        let Some(end) = rest.find('"') else { break };
        let name = rest[..end].to_string();
        let after_name = &rest[end..];
        let Some(url_at) = after_name.find("url: \"") else {
            continue;
        };
        let after_url = &after_name[url_at + "url: \"".len()..];
        let Some(url_end) = after_url.find('"') else { break };
        // `#/home` and `?type=svg` address a route or a variant inside the
        // document, not a different file.
        let url = after_url[..url_end]
            .split(['#', '?'])
            .next()
            .unwrap_or_default()
            .to_string();
        suites.push((name, url));
    }
    suites
}

/// The first suite document `root` is missing, or `None` when they are all there.
///
/// `suite` limits the check to one suite; `None` checks every suite listed by
/// `resources/tests.mjs`. A mirror without `tests.mjs` reports that file itself,
/// so a caller can skip instead of measuring against a document that never
/// loaded.
pub fn missing_suite_document(
    root: &std::path::Path,
    suite: Option<&str>,
) -> Option<std::path::PathBuf> {
    let tests_mjs = root.join("resources/tests.mjs");
    let Ok(text) = std::fs::read_to_string(&tests_mjs) else {
        return Some(tests_mjs);
    };
    for (name, url) in suite_urls(&text) {
        if suite.is_some_and(|wanted| wanted != name) {
            continue;
        }
        let path = root.join("resources").join(&url);
        if !path.exists() {
            return Some(path);
        }
    }
    None
}
