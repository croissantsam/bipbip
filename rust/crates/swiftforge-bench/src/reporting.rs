//! The pass/fail rule for one Speedometer suite, and the line that prints it.
//!
//! The official runner times a step even when the page's own listener threw,
//! and it never compares the steps it recorded with the steps the suite
//! declared. A suite that records two plausible timings after doing nothing
//! answers OK that way. `Editor-CodeMirror` and `Editor-TipTap` did exactly
//! that (`docs/performance/speedometer-run.md`, 2026-12-10).

/// The prefix `Context::report_error` puts on every page error it captures.
const UNCAUGHT: &str = "[uncaught]";

/// The most console errors one failure line repeats; the rest are counted.
const SHOWN_ERRORS: usize = 3;

/// The steps `iterations` runs must record when the suite declares `declared`
/// per iteration.
pub fn expected_steps(declared: usize, iterations: u32) -> usize {
    declared * iterations as usize
}

/// The uncaught page errors among the console lines, without their prefix.
fn uncaught_errors(console: &[String]) -> Vec<&str> {
    console
        .iter()
        .filter_map(|line| line.strip_prefix(UNCAUGHT))
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .collect()
}

#[derive(Debug, Clone)]
pub struct Verdict {
    pub ok: bool,
    pub error: String,
}

/// Why a finished suite is not a pass, or an empty error when it is one.
///
/// A throwing listener cannot fail a step by itself: the runner has no error
/// hook, so the throw exists only in the captured console. A suite that
/// recorded fewer steps than it declared ran less work than it reports. Both
/// are failures, and the error text says which one.
pub fn suite_verdict(
    done: bool,
    runner_error: &str,
    recorded: usize,
    expected: usize,
    console: &[String],
) -> Verdict {
    let mut reasons: Vec<String> = Vec::new();
    let runner_error = runner_error.trim();
    if !runner_error.is_empty() {
        reasons.push(runner_error.to_string());
    }
    let uncaught = uncaught_errors(console);
    if !uncaught.is_empty() {
        let shown = uncaught
            .iter()
            .take(SHOWN_ERRORS)
            .copied()
            .collect::<Vec<_>>()
            .join(" | ");
        reasons.push(format!(
            "uncaught page error: {shown}{}",
            match uncaught.len().saturating_sub(SHOWN_ERRORS) {
                0 => String::new(),
                more => format!(" (+{more} more)"),
            }
        ));
    }
    if recorded == 0 {
        // The official runner calls `didRunSuites` from `_finishRunAllSuites`
        // even when a suite threw, so an empty measurement set with no error
        // text is a failure, not a pass: no recorded test is never a result.
        reasons.push("no test recorded (runner finished with empty measurements)".to_string());
    } else if expected > 0 && recorded < expected {
        reasons.push(format!("recorded {recorded} of {expected} declared steps"));
    }
    if !done {
        reasons.push("runner did not finish".to_string());
    }
    Verdict {
        ok: reasons.is_empty(),
        error: reasons.join("; "),
    }
}

/// One suite's result, as the harness prints it after the run.
#[derive(Debug, Clone)]
pub struct SuiteReport {
    pub name: String,
    pub ok: bool,
    pub total: Option<f64>,
    /// Steps the runner recorded, over every iteration.
    pub tests: usize,
    /// Steps the suite declared for the same iterations; 0 when unreadable.
    pub expected: usize,
    pub error: String,
    pub elapsed: f64,
}

impl SuiteReport {
    /// The one-line result. `tests=N/expected` prints for every suite, so a
    /// reader sees a short run without searching the log.
    pub fn line(&self, index: usize, count: usize) -> String {
        // `0` would read as "the suite declares no step". An unreadable
        // declaration is not that, so it prints `?` and never a zero.
        let steps = if self.expected > 0 {
            format!("{}/{}", self.tests, self.expected)
        } else {
            format!("{}/?", self.tests)
        };
        if self.ok {
            format!(
                "[{index}/{count}] OK   {:<42} total={:>10.3} ms  tests={steps}  wall={:.1} ms",
                self.name,
                self.total.unwrap_or(f64::NAN),
                self.elapsed
            )
        } else {
            format!(
                "[{index}/{count}] FAIL {:<42} tests={steps} wall={:.1} ms error={}",
                self.name, self.elapsed, self.error
            )
        }
    }
}
