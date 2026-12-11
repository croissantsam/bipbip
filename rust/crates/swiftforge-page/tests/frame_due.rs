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
