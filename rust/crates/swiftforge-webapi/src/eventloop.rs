//! A minimal event loop: run JS, then drain timers, dispatching callbacks.

use swiftforge_js::{Interpreter, Value};

use crate::context::WebContext;
use crate::event::dispatch_dom_event_with;

/// A unit of work for the loop.
pub enum Task {
    /// Run a timer callback (already resolved to a Value).
    Timer(Value),
}

/// The page event loop.
pub struct EventLoop;

impl EventLoop {
    /// Execute a program, then run all due timers to completion (M2: no real
    /// time; timers fire in virtual-clock order). Returns the last JS value.
    pub fn run(interp: &mut Interpreter, ctx: &WebContext, program: &swiftforge_js::ast::Program) -> swiftforge_js::Result<Value> {
        let result = interp.run(program)?;
        Self::pump(interp, ctx)?;
        Ok(result)
    }

    /// Evaluate a module source (cached by `url`, in its own module scope), then
    /// run all due timers to completion. Used for top-level module entry points
    /// so the module is evaluated exactly once and shared with later `import`s.
    pub fn run_module_source(interp: &mut Interpreter, ctx: &WebContext, source: &str, url: &str) -> swiftforge_js::Result<Value> {
        let result = interp.eval_module_cached_url(source, url)?;
        Self::pump(interp, ctx)?;
        Ok(result)
    }

    /// Drain timers (firing each in virtual-clock order) and microtasks.
    ///
    /// Bounded to avoid an infinite loop when a page schedules a recurring
    /// `setInterval`: an interval re-uses the same timer id and reschedules
    /// itself forever, so draining "to completion" in virtual time would never
    /// terminate. A generous cap lets React's `setTimeout` scheduler chains
    /// (which allocate fresh ids and end naturally) finish, while runaway
    /// intervals stop. Override with `SF_PUMP_MAX`.
    fn pump(interp: &mut Interpreter, ctx: &WebContext) -> swiftforge_js::Result<()> {
        let max: u64 = std::env::var("SF_PUMP_MAX")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(50_000);
        let mut fired: u64 = 0;
        loop {
            let cb = ctx.state.timers.borrow_mut().fire_next();
            match cb {
                Some(cb) if fired < max => {
                    fired += 1;
                    interp.invoke(Value::Undefined, cb, Vec::new())?;
                    interp.drain_microtasks()?;
                }
                _ => break,
            }
        }
        interp.drain_microtasks()?;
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
        let handlers = ctx.state.handlers.borrow().clone();
        dispatch_dom_event_with(interp, &ctx.state.dom, target, event_type, &handlers, fields);
    }
}