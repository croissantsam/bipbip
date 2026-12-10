//! The opt-in stage budget (ADR 0050, step 0) counts only when it is asked to.
//!
//! Why: the split is what decides whether the execution-model rewrite is worth
//! its risk. A counter that answers a number without a measurement being on, or
//! that stays at zero while a page runs, would make that decision on a number
//! nobody took.

use swiftforge_page::{InteractivePage, Viewport};

fn page() -> InteractivePage {
    InteractivePage::new(
        "<body style='margin:0'><div id='a' style='width:10px;height:10px'></div></body>",
        Viewport {
            width: 200.0,
            height: 100.0,
        },
    )
}

const TICK: &str = "var a = document.getElementById('a'); \
                    a.setAttribute('style', 'width:20px;height:10px'); \
                    a.id; 'ok'";

#[test]
fn a_page_that_never_asked_reports_no_budget() {
    let mut page = page();
    // The DOM flag is thread-local and the tests share a thread pool, so this
    // test says "off" itself instead of trusting the thread's history.
    page.set_stage_budget(false);
    page.run_script(TICK).expect("the tick");
    page.render();
    let totals = page.stage_totals();
    assert_eq!(
        totals.cascade + totals.layout + totals.display + totals.raster,
        0.0,
        "the frame stages were summed without the budget being on"
    );
    assert_eq!(page.script_time_ms(), 0.0, "script was timed unasked");
    assert_eq!(page.dom_ops(), 0, "the DOM funnels were timed unasked");
}

#[test]
fn the_budget_counts_a_script_a_dom_call_and_a_frame() {
    let mut page = page();
    page.set_stage_budget(true);
    page.run_script(TICK).expect("the tick");
    page.render();
    assert!(
        page.script_time_ms() > 0.0,
        "the script entry took no measurable time"
    );
    assert!(
        page.dom_ops() > 0,
        "a node write was not seen by the DOM clock"
    );
    let totals = page.stage_totals();
    assert!(
        totals.cascade + totals.layout + totals.display + totals.raster > 0.0,
        "a rendered frame added nothing to the stage totals"
    );
}

#[test]
fn turning_the_budget_on_restarts_the_counters() {
    let mut page = page();
    page.set_stage_budget(true);
    page.run_script(TICK).expect("the tick");
    assert!(page.script_time_ms() > 0.0);
    page.set_stage_budget(true);
    assert_eq!(page.script_time_ms(), 0.0, "a second run kept the first one's time");
    assert_eq!(page.dom_ops(), 0, "a second run kept the first one's calls");
}
