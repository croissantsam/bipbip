//! The frame-due question the host's display link asks (ADR 0055 D1).
//!
//! The shell used to run a 60 Hz timer and call `hasAnimations`. That timer
//! guessed the display's rate and asked a question that is not the one a frame
//! needs: a page with a timer due in 50 ms animates nothing, and a page that is
//! not even on screen was still asked about every 16 ms.

use swiftforge_page::{InteractivePage, Viewport};

const VIEWPORT: Viewport = Viewport {
    width: 800.0,
    height: 600.0,
};

/// How many console lines hold `marker`. A frame's script writes one line, so
/// this counts frames without asking the page to run a script (a script would
/// pump the timers and change what the test measures).
fn count(page: &InteractivePage, marker: &str) -> usize {
    page.console_output()
        .iter()
        .filter(|line| line.contains(marker))
        .count()
}

#[test]
fn a_page_with_no_animation_and_no_timer_reports_no_frame_due() {
    let mut page = InteractivePage::new("<p>idle</p>", VIEWPORT);
    page.render();

    assert!(
        !page.frame_due(0.0),
        "an idle page is not a frame: the display link must do nothing"
    );
    assert!(
        !page.frame_due(1000.0),
        "time alone does not make a frame; nothing on this page moves"
    );
    assert!(
        !page.frame_due(1016.0),
        "a whole second later is still not a reason to draw"
    );
}

#[test]
fn a_hidden_page_is_not_due_until_its_timers_fire() {
    // A waiting animation frame is not enough when the window is off screen.
    let mut animating = InteractivePage::new("<p>animating</p>", VIEWPORT);
    animating.render();
    // A pending animation frame is what an animating page looks like to this
    // side: the callback runs at the next frame.
    let _ = animating.run_script("requestAnimationFrame(() => { document.title = 'tick'; })");
    assert!(
        animating.frame_due(0.0),
        "a page that asks for the next frame is drawn"
    );
    animating.set_visible(false);
    assert!(animating.is_hidden());
    assert!(
        !animating.frame_due(100.0),
        "a hidden page is not drawn, even with an animation frame waiting"
    );
    animating.set_visible(true);
    assert!(
        animating.frame_due(116.0),
        "on screen again, the waiting frame runs"
    );

    // A due timer is the one reason a hidden page still gets a frame.
    let mut polling = InteractivePage::new("<p>polling</p>", VIEWPORT);
    polling.render();
    polling.set_visible(false);
    // A browser holds `setTimeout(…, 30)` for 30 ms; this engine's load pump
    // fires every timer as soon as the script returns. Spending the timer
    // allowance first is how a test reaches the state a running page is in: a
    // timer that waits.
    polling.set_pump_budget(0);
    let _ = polling.run_script("setTimeout(() => { document.title = 'later'; }, 30)");
    polling.set_pump_budget(1_000_000);
    assert!(
        !polling.frame_due(10.0),
        "10 ms after the last tick is too early for a 30 ms timer"
    );
    assert!(
        polling.frame_due(200.0),
        "a due timer fires in a hidden page: the frame runs it"
    );
}

/// The shell drops the ticks that arrive while the engine is busy (D1). When
/// the thread comes free, one frame must run — not one per missed refresh, and
/// not none.
#[test]
fn a_long_script_then_three_ticks_run_one_frame() {
    let mut page = InteractivePage::new("<p>busy</p>", VIEWPORT);
    page.render();
    let _ = page.run_script(
        "var frames = 0;
         function step() { frames++; console.log('frame ' + frames); requestAnimationFrame(step); }
         requestAnimationFrame(step);",
    );
    // The thread is held by a script nobody can interrupt, for longer than three
    // 60 Hz ticks (about 50 ms).
    let busy = page.run_script("var until = Date.now() + 80; while (Date.now() < until) {}");
    assert!(busy.is_ok(), "the busy loop must run: the tick coalescing is about a held thread");

    // Three ticks arrive while nothing can draw. `frame_due` is all the host
    // calls; it must not draw by itself.
    assert!(page.frame_due(0.0));
    assert!(page.frame_due(17.0));
    assert!(page.frame_due(33.0));
    assert_eq!(count(&page, "frame "), 0, "a tick alone draws nothing");

    // The thread is free: one frame runs, and the callback runs once.
    page.render();
    assert_eq!(
        count(&page, "frame "),
        1,
        "three missed ticks run one frame, not three"
    );
    assert!(
        page.frame_due(50.0),
        "the page asks for the next frame, so the next tick draws"
    );
}

/// A frame that arrives late must not replay the wait. The timer clock moves by
/// at most 250 ms per frame, so a page that was busy for a second does not fire
/// a second of timers inside one frame (ADR 0055 D6).
#[test]
fn the_animation_clock_never_advances_more_than_250_ms_in_one_frame() {
    let mut page = InteractivePage::new("<p>late</p>", VIEWPORT);
    page.render();
    // A timer that waits 300 ms. A script's pump fires every timer it can, so
    // the allowance is spent first and the timer stays queued (the same trick as
    // in `a_hidden_page_is_not_due_until_its_timers_fire`).
    page.set_pump_budget(0);
    let _ = page.run_script("setTimeout(() => { console.log('timer fired'); }, 300)");
    page.set_pump_budget(1_000_000);

    std::thread::sleep(std::time::Duration::from_millis(600));
    page.render();
    assert_eq!(
        count(&page, "timer fired"),
        0,
        "600 ms of wall time moved the clock 250 ms, not 600"
    );

    std::thread::sleep(std::time::Duration::from_millis(120));
    page.render();
    assert_eq!(
        count(&page, "timer fired"),
        1,
        "the next frame carries the clock past 300 ms"
    );
}
