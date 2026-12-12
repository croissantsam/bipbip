//! The frame boundary: what a frame keeps from the one it replaces, and what it
//! owes the document (timer allowance, `requestAnimationFrame` callbacks, the
//! `:hover`/`:focus` chains) before the cascade reads it.

use super::super::*;

/// What the frame this one replaces left behind: its pixels, the display list
/// they were rasterized from, and that list's op keys.
pub(super) struct FrameMemory {
    pub(super) canvas: Option<Canvas>,
    pub(super) list: Option<DisplayList>,
    pub(super) keys: Vec<u64>,
}

impl InteractivePage {
    /// Open a frame: take the previous pixels, then run what the frame boundary
    /// owes the document before the cascade runs.
    pub(super) fn begin_frame(&mut self) -> FrameMemory {
        // The frame this one replaces: a change that stays local is repainted
        // over its pixels instead of starting from an empty canvas.
        let canvas = self.last_canvas.take();
        let list = self.display_list.take();
        let keys = std::mem::take(&mut self.display_keys);
        // A frame ends the load's pumping: hand the document a fresh timer
        // allowance, so a page that stays up keeps its animations and handlers
        // instead of running dry once the load has spent its thousand fires.
        self.ctx.renew_pump_allowance();
        // A frame boundary: run the `requestAnimationFrame` callbacks queued for
        // it before the cascade, so what they changed is what gets painted.
        self.run_animation_frame();
        // The frame pump renders the page's audio too: a page that plays sound
        // produces its samples here, without its script ever reading
        // `AudioContext.currentTime` (ADR 0078). The timer clock has just
        // advanced, so the graph renders exactly the time this frame covers.
        swiftforge_webaudio::pump();
        // A caller that owns the clock (a test rendering chosen instants) pins
        // it; a normal page follows the frame clock, as `@keyframes` does.
        if !swiftforge_css::anim_time_overridden() {
            swiftforge_css::set_anim_time(self.created.elapsed().as_secs_f64() as f32 * 1000.0);
        }
        // A page's Web Animations are sampled at this frame's clock; the values
        // reach the cascade through `swiftforge_css` and win over the sheet
        // (ADR 0081).
        let had_animated_values = swiftforge_css::has_animation_overrides();
        let animated = swiftforge_web_animations::tick(swiftforge_css::animation_clock_ms());
        swiftforge_css::set_animation_overrides(animated);
        // A frame that carries an animated value, or that follows one, takes the
        // full cascade: the value is not part of the document, so the style
        // cache cannot see it move or go away.
        if had_animated_values || swiftforge_css::has_animation_overrides() {
            self.style_cache = Default::default();
        }
        // A running transition or animation needs one frame per step. Queuing
        // an empty animation frame is what tells the host to draw the next one;
        // it stops by itself when the last one reaches its value.
        if swiftforge_css::has_running_transitions() || swiftforge_web_animations::has_running() {
            // A step changes a computed style while the document and the sheet
            // stay put, which is exactly what the style cache treats as "nothing
            // moved". Dropping it gives the cascade the full walk a step needs.
            self.style_cache = Default::default();
            let noop = swiftforge_js::Value::Function(std::rc::Rc::new(
                swiftforge_js::Function::Native(Box::new(|_it, _t, _a| {
                    Ok(swiftforge_js::Value::Undefined)
                })),
            ));
            self.ctx.state.timers.borrow_mut().schedule_raf(noop);
        }
        // `:hover` is a property of the document being cascaded, so the chain is
        // rebuilt from this page's DOM on every render rather than left behind
        // by whichever page rendered last.
        swiftforge_css::set_hover_chain(self.hover_chain());
        // Focus is a document property too, and the click that moved it may have
        // changed which `:focus` / `:focus-within` rules apply.
        swiftforge_css::set_focus_chain(self.focus_chain());
        // `:visited` reads the session history this embedder handed the page,
        // resolved against the document's URL, so a missing history means no
        // link is visited rather than a match left behind by another page.
        swiftforge_css::set_visited_links(
            self.ctx.state.page_url.borrow().clone(),
            std::rc::Rc::clone(&self.session_history),
        );
        // `style-src` without `'unsafe-inline'` suppresses `style` attributes;
        // `<style>` elements are skipped by `collect_css`.
        swiftforge_css::set_inline_styles(self.inline_styles_allowed());
        FrameMemory { canvas, list, keys }
    }

    /// Run the callbacks queued for this frame's `requestAnimationFrame`, then
    /// every timer that is due, then the microtasks they queued. The virtual
    /// clock moves one frame only when an animation frame was waiting.
    ///
    /// The shell only pumps a page it is drawing, so a page that waits on a
    /// timer between frames sleeps forever without this (Speedometer's runner
    /// awaits a timer between tests and stopped at the second one).
    fn run_animation_frame(&mut self) {
        // Callbacks that resume async work must hand control back to the host
        // rather than pump the loop to settlement: the work then continues in
        // the following frames, and the page stays responsive while it runs.
        let previous_pump = self.interp.pump_host_on_await;
        let previous_deadline = self.interp.microtask_deadline;
        self.interp.pump_host_on_await = false;
        self.interp.microtask_deadline =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
        // The clock moves by the real time since the last frame, so a timer due
        // in 50 ms fires in about 50 ms of wall time, as in a browser.
        let elapsed = self.last_frame_at.elapsed().as_secs_f64() * 1000.0;
        self.last_frame_at = std::time::Instant::now();
        self.ctx
            .state
            .timers
            .borrow_mut()
            .advance_by(elapsed.min(250.0));
        if self.ctx.state.timers.borrow().has_raf() {
            let callbacks = self.ctx.state.timers.borrow_mut().take_raf();
            for cb in callbacks {
                if let Err(e) = self
                    .interp
                    .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
                {
                    self.ctx
                        .state
                        .console
                        .borrow_mut()
                        .push(format!("requestAnimationFrame: {e}"));
                }
            }
            let _ = self.interp.drain_microtasks();
        }
        // Timers, including those the frame's own document queued. Bounded by a
        // real-time slice: a page whose timer re-arms itself at 0 ms is due
        // again immediately, and a frame must still end.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let mut fired = 0u32;
        loop {
            if fired >= 5_000 || std::time::Instant::now() >= deadline {
                break;
            }
            let Some(cb) = self.ctx.pump_due_timer() else {
                break;
            };
            fired += 1;
            if let Err(e) = self
                .interp
                .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
            {
                self.ctx
                    .state
                    .console
                    .borrow_mut()
                    .push(format!("timer: {e}"));
            }
            let _ = self.interp.drain_microtasks();
        }
        // An event queued by a socket or an event stream's reader thread is a
        // page task: the frame is the pump that delivers it, and the cascade
        // that follows paints what its listeners changed.
        if let Err(e) = self.ctx.poll_sources(&mut self.interp) {
            self.ctx
                .state
                .console
                .borrow_mut()
                .push(format!("event source: {e}"));
        }
        self.interp.pump_host_on_await = previous_pump;
        self.interp.microtask_deadline = previous_deadline;
    }
}
