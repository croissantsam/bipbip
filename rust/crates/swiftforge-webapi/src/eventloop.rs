//! A minimal event loop: run JS, then drain timers, dispatching callbacks.

use swiftforge_js::{Interpreter, Value};

use crate::context::WebContext;
use crate::event::dispatch_dom_event;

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
        // Drain timers, then microtasks after each callback.
        loop {
            let cb = ctx.state.timers.borrow_mut().fire_next();
            match cb {
                Some(cb) => {
                    interp.invoke(Value::Undefined, cb, Vec::new())?;
                    interp.drain_microtasks()?;
                }
                None => break,
            }
        }
        interp.drain_microtasks()?;
        Ok(result)
    }

    /// Dispatch a DOM event to a target node (bubbling), invoking handlers.
    pub fn dispatch(
        interp: &mut Interpreter,
        ctx: &WebContext,
        target: swiftforge_dom::NodeId,
        event_type: &str,
    ) {
        let handlers = ctx.state.handlers.borrow().clone();
        dispatch_dom_event(interp, &ctx.state.dom, target, event_type, &handlers);
    }
}