//! The host's frame clock: when may the embedder draw this page? (ADR 0055 D1.)
//!
//! The display link belongs to the host — one per window — so the page answers a
//! question instead of owning a timer. The answer keeps three promises:
//!
//! - an idle page is never drawn, so an open tab with nothing moving costs one
//!   call per display refresh and no style, layout or raster work;
//! - an animating page is drawn at the display's pace, because the host's clock
//!   is the display's clock, not a guessed 60 Hz;
//! - a hidden page is not drawn, but its timers still fire: a page that polls
//!   in a background tab must keep running, at the host's throttled pace.

use super::*;

impl InteractivePage {
    /// Whether the host may draw this page now.
    ///
    /// `now_ms` is the host's monotonic clock in milliseconds, the same clock on
    /// every call. The page measures the gap between two calls, so a timer due
    /// in 50 ms fires about 50 ms later whatever the display's period is.
    ///
    /// Answers `true` for a pending CSS animation, a pending
    /// `requestAnimationFrame`, or a timer due within the gap since the last
    /// call. Everything else is not a frame.
    pub fn frame_due(&mut self, now_ms: f64) -> bool {
        let elapsed = match self.last_tick_ms {
            Some(previous) if now_ms >= previous => (now_ms - previous).min(250.0),
            // The first call, or a clock that went backwards: no gap to measure,
            // so only a timer already due counts.
            _ => 0.0,
        };
        self.last_tick_ms = Some(now_ms);
        // A page that plays sound needs its frames, even when nothing on it
        // moves: the frame pump is what renders the graph (ADR 0078).
        if swiftforge_webaudio::is_playing() {
            return true;
        }
        let timer_due = self.ctx.state.timers.borrow().due_within(elapsed);
        if self.hidden {
            // Off screen: no frame, no animation step. A due timer is the one
            // reason left to draw, and drawing it is how the timer fires.
            return timer_due;
        }
        timer_due
            || self.has_animations
            // An event the page has not seen is a reason to draw: the only pump
            // that delivers it is the one a frame runs.
            || self.ctx.pending_event_source()
            || self.ctx.state.timers.borrow().has_raf()
            || self
                .frames
                .iter_mut()
                .any(|(_, frame)| frame.page.frame_due(now_ms))
    }

    /// Tell the page whether its window is on screen.
    ///
    /// A hidden page keeps its DOM, its timers and its scroll; it only stops
    /// being drawn. The host sends `false` for a covered window, a minimised one
    /// and a background tab.
    pub fn set_visible(&mut self, visible: bool) {
        self.hidden = !visible;
    }

    /// Whether the page is hidden (diagnostics and tests).
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }
}
