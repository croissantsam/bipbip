//! The event loop's timer allowance belongs to the document, not to one pump.
//!
//! The pump runs after every script and module evaluation. A page whose timers
//! re-arm themselves — React's scheduler re-schedules `setTimeout(…, 0)` while
//! the virtual clock it compares against never advances — used to get a fresh
//! 50 000-fire cap per module, burning minutes of callbacks before the first
//! frame on a real site. These tests say the allowance is spent once, that it
//! comes back when the page is drawn or interacts, and that the real-time slice
//! actually bounds a single pump.

use std::time::{Duration, Instant};

use swiftforge_page::{InteractivePage, Viewport};

/// A chain like React's scheduler: every callback re-arms the next tick.
const FOREVER: &str = r#"
    let ticks = 0;
    function tick() { ticks = ticks + 1; setTimeout(tick, 0); }
    setTimeout(tick, 0);
"#;

fn page() -> InteractivePage {
    InteractivePage::new(
        "<div id=app></div>",
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    )
}

#[test]
fn the_timer_allowance_is_spent_per_document_not_per_module() {
    let mut page = page();
    let allowance = page.pump_budget_remaining();
    assert!(
        allowance > 0 && allowance < 50_000,
        "a fresh document must get a real allowance, got {allowance}"
    );
    assert_eq!(page.pump_fires(), 0, "nothing has fired yet");

    let started = Instant::now();
    for module in 0..3 {
        page.run_script(FOREVER).expect("the chain runs");
        assert!(
            page.pump_fires() <= allowance,
            "module {module} pushed the document to {} timer fires: the allowance \
             was renewed per module instead of spent per document",
            page.pump_fires()
        );
    }

    assert!(
        page.pump_exhausted(),
        "a chain that re-arms itself must spend the whole allowance"
    );
    assert_eq!(
        page.pump_fires() + page.pump_budget_remaining(),
        allowance,
        "every fire is subtracted once, never refunded"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "three modules took {:?}: the pump is not bounded",
        started.elapsed()
    );
}

/// A chain whose callbacks burn real time (self-calibrated on `performance.now`)
/// and whose length is far beyond any slice a test asks for: a working bound
/// stops it long before its own end, and a broken one fails instead of hanging.
const SLOW_CHAIN: &str = r#"
    let ticks = 0;
    function tick() {
        ticks = ticks + 1;
        const until = performance.now() + 5;
        while (performance.now() < until) {}
        if (ticks < 200) { setTimeout(tick, 0); }
    }
    setTimeout(tick, 0);
"#;

/// The callbacks one pump call fires when it may spend `slice`, plus the
/// document's total fires. Same page, chain and machine: only the slice changes.
fn ticks_under_slice(slice: Duration) -> (u64, u64) {
    let mut page = page();
    // A large allowance: only the clock can cut this chain short.
    page.set_pump_budget(100_000);
    page.set_pump_slice(slice);
    page.run_script(SLOW_CHAIN).expect("the chain runs");
    let ticks = page.run_script("ticks").expect("reads back").to_number() as u64;
    (ticks, page.pump_fires())
}

#[test]
fn the_real_time_slice_scales_the_pump_and_bounds_it() {
    // Two slices on the same machine, in the same run: comparing them keeps the
    // proof meaningful on a loaded machine, where the absolute tick count falls
    // but a longer slice still buys proportionally more callbacks.
    let (short, short_fires) = ticks_under_slice(Duration::from_millis(100));
    let (long, long_fires) = ticks_under_slice(Duration::from_millis(400));

    assert!(
        short_fires < 100_000 && long_fires < 100_000,
        "the allowance, not the clock, was the bound ({short_fires}, {long_fires} fires)"
    );
    assert!(
        short < 200 && long < 200,
        "the chain reached its own end ({short}, {long} ticks): nothing cut the pump short"
    );
    assert!(short >= 2, "a 100 ms slice fired {short} callbacks");
    assert!(
        long >= 2 * short,
        "400 ms fired {long} callbacks, 100 ms fired {short}: the slice does not scale the pump"
    );
}

#[test]
fn an_event_dispatch_renews_the_timer_allowance() {
    let mut page = InteractivePage::new(
        "<button id=b>go</button>",
        Viewport {
            width: 400.0,
            height: 200.0,
        },
    );
    page.run_script(FOREVER).expect("the chain runs");
    assert!(
        page.pump_exhausted(),
        "the chain spends the load's allowance"
    );
    assert_eq!(page.pump_budget_remaining(), 0, "nothing is left over");

    // A handler that schedules timer work, registered while the allowance is
    // gone: only the dispatch can give the pump anything to do again.
    page.run_script(
        r#"
        let clicks = 0;
        let handled = 0;
        function tick() { handled = handled + 1; setTimeout(tick, 0); }
        document.getElementById("b").addEventListener("click", function () {
            clicks = clicks + 1;
            setTimeout(tick, 0);
        });
        "#,
    )
    .expect("the handler registers");
    let fired = page.pump_fires();

    let button = {
        let dom = page.dom();
        let d = dom.borrow();
        d.descendants(d.root())
            .into_iter()
            .find(|&id| d.node(id).attributes().get("id") == Some("b"))
            .expect("the button exists")
    };
    page.dispatch(button.0, "click");

    assert!(
        !page.pump_exhausted(),
        "an interaction must renew the allowance"
    );
    assert!(
        page.pump_budget_remaining() > 0,
        "a page keeps its timers after the user acts"
    );
    assert_eq!(
        page.run_script("clicks").expect("reads back").to_number(),
        1.0,
        "the dispatch ran the handler"
    );
    assert!(
        page.pump_fires() > fired,
        "the handler's timers fire again once the click renewed the allowance"
    );
}
