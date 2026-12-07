//! A minimal event loop: run JS, then drain timers, dispatching callbacks.
//!
//! The pump is bounded per *document*: [`PUMP_BUDGET`] timer fires, plus
//! [`PUMP_MS`] of real time per call. A rendered frame or an event dispatch
//! hands the document a fresh allowance. The policy, its rationale and the
//! tests that pin it are in `docs/standards/eventloop.md`.

use std::time::{Duration, Instant};

use swiftforge_js::{Interpreter, Value};

use crate::context::WebContext;
use crate::event::dispatch_dom_event_with;

/// Timer fires a document may spend in [`EventLoop::pump`] before its event
/// loop is considered starved. Override with `SF_PUMP_TOTAL`.
pub const PUMP_BUDGET: u64 = 1_000;

/// Real time one [`EventLoop::pump`] call may spend firing timers. Override
/// with `SF_PUMP_MS`.
pub const PUMP_MS: u64 = 100;

/// The allowance a document starts with, and gets back on a frame or an
/// interaction (`SF_PUMP_TOTAL` wins over [`PUMP_BUDGET`]).
pub fn default_pump_budget() -> u64 {
    std::env::var("SF_PUMP_TOTAL")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(PUMP_BUDGET)
}

/// The real time one pump call may spend: the document's own slice, else
/// `SF_PUMP_MS`, else [`PUMP_MS`].
fn pump_time_slice(ctx: &WebContext) -> Duration {
    match ctx.state.pump_slice.get() {
        Some(slice) => slice,
        None => std::env::var("SF_PUMP_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_millis(PUMP_MS)),
    }
}

impl WebContext {
    /// Hand the document a fresh timer allowance.
    ///
    /// A frame and a user interaction both mean the load is over: the allowance
    /// bounds what a page burns *while it loads*, not what it may do once it is
    /// on screen. [`EventLoop::pump`] itself never renews it, so the work
    /// cannot be multiplied by the number of scripts and modules.
    pub fn renew_pump_allowance(&self) {
        self.state.pump_budget.set(default_pump_budget());
    }
}

/// The page event loop.
pub struct EventLoop;

impl EventLoop {
    /// Execute a program, then run all due timers to completion (M2: no real
    /// time; timers fire in virtual-clock order). Returns the last JS value.
    pub fn run(
        interp: &mut Interpreter,
        ctx: &WebContext,
        program: &swiftforge_js::ast::Program,
    ) -> swiftforge_js::Result<Value> {
        let result = interp.run(program)?;
        Self::pump(interp, ctx)?;
        Ok(result)
    }

    /// Evaluate a module source (cached by `url`, in its own module scope), then
    /// run all due timers to completion. Used for top-level module entry points
    /// so the module is evaluated exactly once and shared with later `import`s.
    pub fn run_module_source(
        interp: &mut Interpreter,
        ctx: &WebContext,
        source: &str,
        url: &str,
    ) -> swiftforge_js::Result<Value> {
        let result = interp.eval_module_cached_url(source, url)?;
        Self::pump(interp, ctx)?;
        Ok(result)
    }

    /// Drain timers (firing each in virtual-clock order) and microtasks, bounded
    /// by the document's allowance and this call's real-time slice.
    ///
    /// A per-call cap alone is not a bound: the pump runs after every script and
    /// module evaluation, so a page whose timers re-arm themselves — React's
    /// scheduler re-schedules `setTimeout(…, 0)` while the virtual clock it
    /// compares against never advances — gets a fresh cap for each module and
    /// spends minutes in callbacks before the first frame. Hence the allowance
    /// is the document's, spent here and renewed only by a frame or a dispatch;
    /// the slice is per call, so one expensive callback cannot eat it all.
    fn pump(interp: &mut Interpreter, ctx: &WebContext) -> swiftforge_js::Result<()> {
        let deadline = Instant::now() + pump_time_slice(ctx);
        loop {
            let remaining = ctx.state.pump_budget.get();
            if remaining == 0 || Instant::now() >= deadline {
                break;
            }
            let Some(cb) = ctx.state.timers.borrow_mut().fire_next() else {
                break;
            };
            ctx.state.pump_budget.set(remaining - 1);
            ctx.state.pump_fires.set(ctx.state.pump_fires.get() + 1);
            interp.invoke(Value::Undefined, cb, Vec::new())?;
            interp.drain_microtasks()?;
        }
        interp.drain_microtasks()?;
        // Observers report on the geometry the page just produced, so they run
        // after the pump's scripts and timers, once per pump.
        ctx.flush_observers(interp)?;
        Ok(())
    }

    /// Dispatch a DOM event to a target node (bubbling), invoking handlers.
    pub fn dispatch(
        interp: &mut Interpreter,
        ctx: &WebContext,
        target: swiftforge_dom::NodeId,
        event_type: &str,
    ) {
        Self::dispatch_with(interp, ctx, target, event_type, &[]);
    }

    /// Dispatch with extra string fields on the event object (`key` for keys).
    pub fn dispatch_with(
        interp: &mut Interpreter,
        ctx: &WebContext,
        target: swiftforge_dom::NodeId,
        event_type: &str,
        fields: &[(&str, &str)],
    ) {
        ctx.renew_pump_allowance();
        let handlers = ctx.state.handlers.borrow().clone();
        dispatch_dom_event_with(
            interp,
            &ctx.state.dom,
            target,
            event_type,
            &handlers,
            fields,
        );
    }

    /// Dispatch an already-built event object (a JS `new CustomEvent(...)`) at
    /// `target`, keeping its `detail` and other fields.
    pub fn dispatch_event(
        interp: &mut Interpreter,
        ctx: &WebContext,
        target: swiftforge_dom::NodeId,
        event: Value,
    ) {
        let event_type = match &event {
            Value::Object(o) => o
                .borrow()
                .get("type")
                .map(|v| v.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        ctx.renew_pump_allowance();
        let handlers = ctx.state.handlers.borrow().clone();
        crate::event::dispatch_event_value(
            interp,
            &ctx.state.dom,
            target,
            event,
            &event_type,
            &handlers,
        );
    }
}
