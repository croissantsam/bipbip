//! Every knob the collector reads from the environment, and the budget each one
//! computes. Read once per thread and cached in a `Cell`, so the safepoint check
//! and the prune tick pay a load, not a `std::env` lookup.

use std::cell::Cell;

use super::{
    DEFAULT_SLICE, FIXED, MAX_SWEEP_PER_TICK, MIN_THRESHOLD, PRUNE_EVERY, REPORT, SLICE, STRESS,
    SWEEP_PER_TICK, THRESHOLD,
};

thread_local! {
    /// The sweep's ceiling for this thread. `usize::MAX` means "not read yet".
    static SWEEP_CAP: Cell<usize> = const { Cell::new(usize::MAX) };
    /// `SF_GC_ROOTS=1` prints the root count at every safepoint; 0 is unread.
    static ROOTS_PROBE: Cell<u8> = const { Cell::new(0) };
}

/// Whether a safepoint should print the roots it pushed. Off by default: the
/// probe exists to show that the root set is filled, and printing on every
/// safepoint would drown a real run.
pub(super) fn roots_probe() -> bool {
    match ROOTS_PROBE.with(|c| c.get()) {
        0 => {
            let on = std::env::var("SF_GC_ROOTS").map(|v| v == "1").unwrap_or(false);
            ROOTS_PROBE.with(|c| c.set(if on { 2 } else { 1 }));
            on
        }
        n => n == 2,
    }
}

pub(super) fn sweep_cap() -> usize {
    let cached = SWEEP_CAP.with(|c| c.get());
    if cached != usize::MAX {
        return cached;
    }
    let value = std::env::var("SF_GC_SWEEP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(MAX_SWEEP_PER_TICK)
        .clamp(SWEEP_PER_TICK, 1 << 20);
    SWEEP_CAP.with(|c| c.set(value));
    value
}

/// The allocation budget of the next collection.
///
/// It is adaptive, because a pass is linear in the live set: collecting every
/// 10 000 allocations when a page keeps a million containers alive would cost far
/// more than the allocations it amortises. After each pass the budget becomes the
/// live container count, clamped to [`MIN_THRESHOLD`] (so a small heap does not
/// thrash the pass) and [`MAX_THRESHOLD`] (so a garbage cluster cannot grow the
/// heap without bound between passes). An explicit `SF_GC_THRESHOLD` pins it.
pub(super) fn threshold() -> usize {
    let cached = THRESHOLD.with(|t| t.get());
    if cached != usize::MAX {
        return cached;
    }
    let explicit = std::env::var("SF_GC_THRESHOLD")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    let (value, fixed) = match explicit {
        Some(n) => (n.max(1), 2),
        None => (MIN_THRESHOLD, 1),
    };
    THRESHOLD.with(|t| t.set(value));
    FIXED.with(|f| f.set(fixed));
    value
}

pub(super) fn stress_enabled() -> bool {
    match STRESS.with(|s| s.get()) {
        0 => {
            let on = std::env::var("SF_GC_STRESS").map(|v| v == "1").unwrap_or(false);
            STRESS.with(|s| s.set(if on { 2 } else { 1 }));
            on
        }
        2 => true,
        _ => false,
    }
}

pub(super) fn report_enabled() -> bool {
    match REPORT.with(|s| s.get()) {
        0 => {
            let on = std::env::var("SF_GC_STATS").map(|v| v == "1").unwrap_or(false);
            REPORT.with(|s| s.set(if on { 2 } else { 1 }));
            on
        }
        2 => true,
        _ => false,
    }
}

/// Thread CPU time, for `SF_GC_PASS_LOG`: a pass that took 5 ms of wall can be
/// 5 ms of work or 0.2 ms of work on a thread the OS did not run, and only the
/// CPU clock tells them apart. macOS only; elsewhere the log reports wall time.
#[cfg(target_os = "macos")]
pub(super) mod cpuclock {
    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
    }
    const CLOCK_THREAD_CPUTIME_ID: i32 = 16;

    pub fn now() -> u64 {
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `clock_gettime` writes the struct it is given.
        unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        (ts.tv_sec as u64) * 1_000_000_000 + ts.tv_nsec as u64
    }
}

thread_local! {
    /// Slow-pass threshold in nanoseconds (`SF_GC_PASS_LOG=<ms>`); `u64::MAX`
    /// means "not read yet", 0 means off. A pass that reaches it prints its
    /// phase split: where a pass goes when it is longer than the slice explains.
    static PASS_LOG: Cell<u64> = const { Cell::new(u64::MAX) };
}

pub(super) fn pass_log_nanos() -> Option<u64> {
    let cached = PASS_LOG.with(|c| c.get());
    let value = if cached == u64::MAX {
        let nanos = std::env::var("SF_GC_PASS_LOG")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|ms| *ms > 0.0)
            .map(|ms| (ms * 1e6) as u64)
            .unwrap_or(0);
        PASS_LOG.with(|c| c.set(nanos));
        nanos
    } else {
        cached
    };
    (value > 0).then_some(value)
}

/// The bounded-pass budget.
pub(super) fn slice_budget() -> usize {
    let cached = SLICE.with(|s| s.get());
    if cached != usize::MAX {
        return cached;
    }
    let value = std::env::var("SF_GC_SLICE")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_SLICE)
        .max(1);
    SLICE.with(|s| s.set(value));
    value
}

/// Set the bounded-pass budget for this thread (tests, probes).
pub fn set_slice(n: usize) {
    assert!(n > 0, "a slice budget must be at least one candidate");
    SLICE.with(|s| s.set(n));
}

/// Pin the allocation threshold for this thread (tests, probes).
pub fn set_threshold(n: usize) {
    assert!(n > 0, "a collection threshold must be at least one allocation");
    THRESHOLD.with(|t| t.set(n));
    FIXED.with(|f| f.set(2));
}

/// The most positions one prune tick can visit: the sweep's ceiling
/// (`MAX_SWEEP_PER_TICK`, or the `SF_GC_SWEEP` override), the `PRUNE_EVERY`
/// handles the tail prune visits, and the up to three extra positions the
/// per-vector minimum can add when the budget is shared. The window is a bound,
/// not a rate; `tests/gc.rs::the_prune_tick_never_visits_more_than_its_ceiling`
/// pins it.
pub fn tick_ceiling() -> usize {
    sweep_cap() + PRUNE_EVERY as usize + 3
}

/// Collect at every safepoint instead of on the allocation threshold.
pub fn set_stress(on: bool) {
    STRESS.with(|s| s.set(if on { 2 } else { 1 }));
}
