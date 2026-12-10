//! Opt-in accounting of where a page's wall time goes (ADR 0050, step 0).
//!
//! Off by default: a normal page reads one `false` flag per entry point and
//! nothing else. A measurement host turns it on with
//! [`InteractivePage::set_stage_budget`] and reads the totals afterwards.
//!
//! Three counters, and what each one can and cannot say:
//!
//! - **script** — time inside the page's script entries (`run_script`,
//!   `run_module`, `dispatch`), outermost only. It includes the DOM work a
//!   script does and the engine's own pumping; render is removed from it, so a
//!   render triggered from a handler is not script.
//! - **dom** — the outermost host entry points inside that time
//!   (`swiftforge-webapi::timing`). A DOM call that runs a listener which calls
//!   DOM again is counted once, at the outer call.
//! - **frame stages** — the same numbers `last_frame_stages` reports, summed
//!   over every render. They are zero on a host that never renders, which is
//!   the Speedometer harness: its totals carry no style, layout or paint at all.

use super::*;

impl InteractivePage {
    /// Turn on the per-suite accounting of ADR 0050, step 0: a clock on this
    /// page's script entries, the DOM clocks inside `swiftforge-webapi`, and the
    /// frame stages summed over every render. Off by default; turning it on
    /// restarts the counters, so two suites on one thread do not add up.
    pub fn set_stage_budget(&mut self, on: bool) {
        self.stage_budget_on = on;
        self.script_depth = 0;
        self.script_ms = 0.0;
        self.stage_totals = FrameStages::default();
        swiftforge_webapi::set_dom_timing(on);
    }

    /// Time inside this page's script entries while the budget was on.
    pub fn script_time_ms(&self) -> f64 {
        self.script_ms
    }

    /// The frame stages summed over every render while the budget was on.
    pub fn stage_totals(&self) -> FrameStages {
        self.stage_totals
    }

    /// Time in the DOM entry points while the budget was on. The counter is
    /// thread-local, so a child frame's DOM work is included in its embedder's
    /// run; its renders are not (they belong to the child page's totals).
    pub fn dom_time_ms(&self) -> f64 {
        swiftforge_webapi::dom_nanos() as f64 / 1.0e6
    }

    /// Outermost DOM entry points timed while the budget was on.
    pub fn dom_ops(&self) -> u64 {
        swiftforge_webapi::dom_ops()
    }

    /// Start a script-entry clock. `Some` only for the outermost entry, so a
    /// dispatch that runs a handler that calls `run_script` is counted once.
    pub(super) fn script_begin(&mut self) -> Option<std::time::Instant> {
        if !self.stage_budget_on {
            return None;
        }
        self.script_depth += 1;
        if self.script_depth == 1 {
            Some(std::time::Instant::now())
        } else {
            None
        }
    }

    /// Close a script-entry clock opened with [`Self::script_begin`].
    pub(super) fn script_end(&mut self, started: Option<std::time::Instant>) {
        if !self.stage_budget_on {
            return;
        }
        self.script_depth = self.script_depth.saturating_sub(1);
        if let Some(started) = started {
            self.script_ms += started.elapsed().as_secs_f64() * 1000.0;
        }
    }

    /// Add one render's stages to the running totals.
    pub(super) fn add_frame_stages(&mut self, s: FrameStages) {
        if !self.stage_budget_on {
            return;
        }
        let t = &mut self.stage_totals;
        t.cascade += s.cascade;
        t.layout += s.layout;
        t.display += s.display;
        t.raster += s.raster;
        t.cascade_candidates += s.cascade_candidates;
        t.cascade_selector_tests += s.cascade_selector_tests;
    }
}
