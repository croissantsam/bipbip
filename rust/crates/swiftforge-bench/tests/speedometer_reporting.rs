//! Why this file exists: the harness used to count a suite as OK when the
//! runner recorded its steps, even when every step's click listener threw and
//! the page never changed (`docs/performance/speedometer-run.md`, 2026-12-10:
//! the two editor suites). These tests build the same shape without the
//! `/tmp/speedo` mirror: a button whose click listener throws, driven through
//! the normal engine path.

use swiftforge_bench::{suite_verdict, SuiteReport};
use swiftforge_page::{InteractivePage, Viewport};

/// The node id of the element that carries this id, as a host finds one.
fn by_id(page: &InteractivePage, id: &str) -> u32 {
    let dom = page.dom();
    let d = dom.borrow();
    d.descendants(d.root())
        .into_iter()
        .find(|&n| d.node(n).attributes().get("id") == Some(id))
        .expect("the element exists")
        .0
}

#[test]
fn a_step_whose_listener_throws_is_not_a_pass() {
    let mut page = InteractivePage::new(
        "<button id=run>Run</button>",
        Viewport {
            width: 400.0,
            height: 200.0,
        },
    );
    page.run_script(
        r#"document.getElementById("run").addEventListener("click", function () {
               throw new Error("listener blew up");
           });"#,
    )
    .expect("the listener registers");
    let button = by_id(&page, "run");
    page.dispatch(button, "click");

    let console = page.console_output();
    assert!(
        console.iter().any(|line| line.contains("click listener")),
        "the engine reports the throwing listener to the host: {console:?}"
    );

    // The runner's own view: finished, both declared steps timed. Only the
    // console knows the step threw.
    let verdict = suite_verdict(true, "", 2, 2, &console);
    assert!(!verdict.ok, "a step whose listener threw is not a pass");
    assert!(
        verdict.error.contains("listener blew up"),
        "the report carries the listener's own error, not just a flag: {}",
        verdict.error
    );

    // The same facts without the console line are a pass: the failure comes
    // from the recorded error, not from a rule that always fails.
    assert!(suite_verdict(true, "", 2, 2, &[]).ok);
}

#[test]
fn a_suite_that_records_fewer_steps_than_it_declares_is_not_a_pass() {
    let verdict = suite_verdict(true, "", 1, 3, &[]);
    assert!(!verdict.ok, "one step of three is not the whole suite");
    assert!(
        verdict.error.contains("1 of 3"),
        "the report says what is short: {}",
        verdict.error
    );

    let report = SuiteReport {
        name: "Synthetic".to_string(),
        ok: verdict.ok,
        total: None,
        tests: 1,
        expected: 3,
        error: verdict.error.clone(),
        elapsed: 1.0,
    };
    assert!(
        report.line(1, 2).contains("tests=1/3"),
        "the line shows the recorded count against the declared one: {}",
        report.line(1, 2)
    );
}

#[test]
fn an_unreadable_declaration_prints_a_question_mark_not_a_zero() {
    // `tests=3/0` would say the suite declares no step, which is false: the
    // declaration could not be read. A reader must not confuse the two.
    let report = SuiteReport {
        name: "Synthetic".to_string(),
        ok: true,
        total: Some(1.0),
        tests: 3,
        expected: 0,
        error: String::new(),
        elapsed: 1.0,
    };
    assert!(
        report.line(1, 1).contains("tests=3/?"),
        "an unknown declaration is not a zero: {}",
        report.line(1, 1)
    );
}
