//! Opt-in wall-clock accounting for the DOM entry points.
//!
//! Why: the execution-model plan (ADR 0050) has to know how much of a slow page
//! is DOM work before it rewrites the object model. Nothing in the engine
//! measured that, and a count of calls is not a time.
//!
//! Where it hooks: the four funnels a DOM operation goes through — node
//! `get_prop`, `set_prop`, `Context::call_method`, and `DOMHandle::call` /
//! `call_static`. A JS property read on a plain object does **not** pay a clock:
//! the caller checks [`enabled`] and that the receiver is a node first.
//!
//! Two rules keep the number honest:
//!
//! - **Off by default.** [`set_dom_timing`] turns it on for a measurement run
//!   and resets the counters; a normal frame reads one thread-local flag.
//! - **Only the outermost call is timed.** A DOM call can run a listener, which
//!   calls DOM again; timing both would count the same instant twice and make
//!   the DOM share look larger than the script it runs.
//!
//! The thread-local is sound because every FFI call runs on the thread that
//! created the engine (ADR 0045), so a page's DOM work never moves threads.

use std::cell::Cell;
use std::time::Instant;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static NANOS: Cell<u64> = const { Cell::new(0) };
    static OPS: Cell<u64> = const { Cell::new(0) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Turn DOM timing on or off. Turning it on resets the counters, so two runs on
/// one thread do not add up.
pub fn set_dom_timing(on: bool) {
    ON.with(|c| c.set(on));
    NANOS.with(|c| c.set(0));
    OPS.with(|c| c.set(0));
    DEPTH.with(|c| c.set(0));
}

/// Whether DOM timing is on. Read once per potential DOM operation.
pub fn enabled() -> bool {
    ON.with(|c| c.get())
}

/// Nanoseconds the outermost DOM entry points have spent so far.
pub fn dom_nanos() -> u64 {
    NANOS.with(|c| c.get())
}

/// Outermost DOM entry points timed so far.
pub fn dom_ops() -> u64 {
    OPS.with(|c| c.get())
}

/// A clock around one DOM entry point. [`DomClock::start`] does nothing when
/// timing is off, so the check costs one load.
pub(crate) struct DomClock {
    started: Option<Instant>,
}

impl DomClock {
    pub(crate) fn start() -> DomClock {
        if !enabled() {
            return DomClock { started: None };
        }
        let depth = DEPTH.with(|c| {
            let d = c.get();
            c.set(d.saturating_add(1));
            d
        });
        DomClock {
            started: if depth == 0 { Some(Instant::now()) } else { None },
        }
    }
}

impl Drop for DomClock {
    fn drop(&mut self) {
        DEPTH.with(|c| c.set(c.get().saturating_sub(1)));
        if let Some(started) = self.started.take() {
            NANOS.with(|c| c.set(c.get().saturating_add(started.elapsed().as_nanos() as u64)));
            OPS.with(|c| c.set(c.get().saturating_add(1)));
        }
    }
}
