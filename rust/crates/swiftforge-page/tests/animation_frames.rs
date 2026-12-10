//! `requestAnimationFrame` runs at a frame boundary, and `render` is the host's
//! frame. A callback queued outside an `await` had no other place to run: the
//! shell only draws a page that reports animations, so Speedometer 3.1's
//! `waitForElement` (a rAF poll) stalled right after the first suite's page
//! loaded and the progress bar never moved.

use swiftforge_page::{InteractivePage, Viewport};

fn page(script: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        &format!("<html><body><div id='out'>no</div><script>{script}</script></body></html>"),
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.run_inline_scripts();
    page
}

#[test]
fn an_animation_frame_runs_at_the_next_render_and_reports_itself() {
    let mut page = page(
        "requestAnimationFrame(() => { document.getElementById('out').textContent = 'frame'; });",
    );
    assert!(
        page.has_animations(),
        "a queued animation frame must keep the host drawing frames"
    );

    page.render();
    assert_eq!(
        page.eval_for_test("document.getElementById('out').textContent"),
        "frame",
        "the callback runs before the frame is laid out and painted"
    );
    assert!(
        !page.has_animations(),
        "with nothing queued the host may stop drawing"
    );
}

#[test]
fn a_callback_that_re_arms_itself_keeps_the_page_animating() {
    let mut page = page(
        "requestAnimationFrame(function tick(){ \
           globalThis.__frames = (globalThis.__frames || 0) + 1; \
           if (globalThis.__frames < 3) requestAnimationFrame(tick); });",
    );
    page.render();
    assert_eq!(page.eval_for_test("String(globalThis.__frames)"), "1");
    assert!(page.has_animations(), "the next frame is already queued");

    page.render();
    page.render();
    assert_eq!(page.eval_for_test("String(globalThis.__frames)"), "3");
    assert!(!page.has_animations(), "the chain has ended");
}

/// A frame boundary also runs the timers that are due, including one the
/// animation-frame callback just queued. The shell only pumps a page it draws,
/// so a page that awaits a timer between frames stopped for good; Speedometer's
/// run advanced two tests and froze.
#[test]
fn a_timer_queued_at_the_frame_boundary_runs_in_the_same_frame() {
    let mut page = page(
        "requestAnimationFrame(() => { \
           setTimeout(() => { document.getElementById('out').textContent = 'timer'; }, 0); });",
    );
    page.render();
    assert_eq!(
        page.eval_for_test("document.getElementById('out').textContent"),
        "timer"
    );
    assert!(!page.has_animations(), "nothing is left to wait for");
}

/// A click handler that starts async work runs to its first `await` and returns;
/// the work finishes at a later frame. It used to pump the loop to settlement, so
/// a click that starts a long job (Speedometer's Start Test) held the call for
/// minutes and the window showed "Loading…" while the job ran.
#[test]
fn an_async_click_handler_yields_and_finishes_at_a_later_frame() {
    let mut page = InteractivePage::new(
        "<html><body style=\"margin:0\">\
         <button id='b' style='width:100px;height:40px'>go</button>\
         <div id='out'>no</div><script>\
         document.getElementById('b').onclick = async () => { \
           await new Promise((r) => setTimeout(r, 30)); \
           document.getElementById('out').textContent = 'done'; };\
         </script></body></html>",
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.run_inline_scripts();
    page.render();

    page.click_at(10.0, 10.0);
    assert_eq!(
        page.eval_for_test("document.getElementById('out').textContent"),
        "no",
        "the handler must hand control back instead of running to the end"
    );

    std::thread::sleep(std::time::Duration::from_millis(40));
    page.render();
    assert_eq!(
        page.eval_for_test("document.getElementById('out').textContent"),
        "done",
        "the awaited work resumes at a later frame"
    );
}
