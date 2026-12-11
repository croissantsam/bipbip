//! The periodic registry prune: a `Weak` keeps its container's shell reserved
//! after the value inside it is gone, so dead handles must be dropped at a rate
//! that follows allocation, not the size of the heap.
//!
//! A tick visits the handles added since the previous one, then a rotating
//! window sized by the backlog it observed. Both are bounded, because a tick runs
//! inside an allocation; `docs/standards/gc.md` records what each window costs.

use std::rc::Weak;

use super::knobs::{report_enabled, sweep_cap};
use super::{GcNode, GcStats, Registry, BACKLOG_DIVISOR, REGISTRY, SINCE, SWEEP_PER_TICK};

/// Handles the registry holds, dead ones included: live containers plus the shells
/// whose handle has not been pruned yet. [`super::stats`] prunes before counting
/// and only reports live containers; this is what tells whether the prune is
/// keeping up.
pub fn tracked() -> [usize; 4] {
    REGISTRY.with(|cell| cell.borrow().tracked())
}

/// Containers allocated on this thread since the interpreter started; the
/// denominator for what the prune costs per allocation.
pub fn allocated() -> u64 {
    REGISTRY.with(|cell| cell.borrow().allocated)
}

/// What the periodic registry prune costs on this thread since the last
/// [`reset_prune_stats`]. The tick runs inside an allocation, so `nanos_max` is
/// the worst that one allocation paid; `visited_max` shows how far the
/// backlog-sized window went (the tail visits are counted too).
#[derive(Clone, Copy, Debug, Default)]
pub struct PruneStats {
    pub ticks: u64,
    pub visited_max: usize,
    pub nanos_max: u64,
    /// Time the prune spent in total since the reset: divided by the containers
    /// allocated over the same span, it is what the window costs per allocation.
    pub nanos_total: u64,
    /// The split of the longest tick: walking the window (`strong_count` and
    /// `swap_remove`) and releasing the dead handles it found. The second one is
    /// the allocator freeing their `Rc` boxes — the only part of a tick the
    /// registry does not control. Only filled under `SF_GC_STATS=1`.
    pub scan_nanos_max: u64,
    pub drop_nanos_max: u64,
}

impl PruneStats {
    pub fn max_us(&self) -> f64 {
        self.nanos_max as f64 / 1e3
    }
}

/// The prune's cost so far on this thread.
pub fn prune_stats() -> PruneStats {
    REGISTRY.with(|cell| {
        let reg = cell.borrow();
        PruneStats {
            ticks: reg.prune_ticks,
            visited_max: reg.prune_visited_max,
            nanos_max: reg.prune_nanos_max,
            nanos_total: reg.prune_nanos_total,
            scan_nanos_max: reg.prune_scan_nanos_max,
            drop_nanos_max: reg.prune_drop_nanos_max,
        }
    })
}

/// Zero the prune's counters, so a probe can time one phase at a time.
pub fn reset_prune_stats() {
    REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        reg.prune_ticks = 0;
        reg.prune_visited_max = 0;
        reg.prune_nanos_max = 0;
        reg.prune_nanos_total = 0;
        reg.prune_scan_nanos_max = 0;
        reg.prune_drop_nanos_max = 0;
    });
}

/// Visit a bounded window of `v` and drop the dead handles.
///
/// `Weak` keeps the allocation reserved after the value inside it was dropped,
/// but a full `retain` is a walk of the whole heap. This visits a bounded window
/// instead and wraps around. Removal is a `swap_remove`: registry order is a
/// locality heuristic for the pass window, never a semantic.
/// Drop handle `i` when its container is gone. `dead` holds it when the caller
/// times the release (`Registry::flush_spares`); otherwise it is freed here.
fn remove_dead(
    v: &mut Vec<Weak<dyn GcNode>>,
    i: usize,
    dead: &mut Option<&mut Vec<Weak<dyn GcNode>>>,
) -> bool {
    if v[i].strong_count() != 0 {
        return false;
    }
    let gone = v.swap_remove(i);
    match dead {
        Some(d) => d.push(gone),
        None => drop(gone),
    }
    true
}

fn prune_window(
    v: &mut Vec<Weak<dyn GcNode>>,
    cursor: &mut usize,
    budget: usize,
    mut dead: Option<&mut Vec<Weak<dyn GcNode>>>,
) -> (usize, usize) {
    if v.is_empty() {
        *cursor = 0;
        return (0, 0);
    }
    if *cursor >= v.len() {
        *cursor = 0;
    }
    let mut visited = 0usize;
    let mut removed = 0usize;
    let mut i = *cursor;
    // Every position costs one visit, dead or alive: a run of dead handles is
    // not a licence to walk the rest of the vector inside one allocation.
    while visited < budget && i < v.len() {
        visited += 1;
        if remove_dead(v, i, &mut dead) {
            removed += 1;
        } else {
            i += 1;
        }
    }
    *cursor = if i >= v.len() { 0 } else { i };
    (visited, removed)
}

/// Visit the `budget` newest handles of `v` and drop the dead ones.
///
/// The rotating [`prune_window`] walks the registry at a fixed rate, so on a heap
/// of a million entries a handle whose container died is only reached after a
/// full lap: minutes of RSS for shells nobody can reach. New handles are appended
/// at the tail, so visiting the tail costs one read per allocation and catches a
/// container that died young — which is the case that produces shells in bulk.
fn prune_tail(
    v: &mut Vec<Weak<dyn GcNode>>,
    budget: usize,
    mut dead: Option<&mut Vec<Weak<dyn GcNode>>>,
) -> usize {
    let mut visited = 0usize;
    let mut i = v.len();
    while visited < budget && i > 0 {
        i -= 1;
        visited += 1;
        remove_dead(v, i, &mut dead);
    }
    visited
}

impl Registry {
    /// Drop every dead handle. `stats()` and `collect()` use this — an explicit
    /// host call may walk the heap; a pass uses [`Registry::prune_some`] instead.
    pub(super) fn prune(&mut self) {
        self.objects.retain(|w| w.strong_count() > 0);
        self.functions.retain(|w| w.strong_count() > 0);
        self.scopes.retain(|w| w.strong_count() > 0);
        self.promises.retain(|w| w.strong_count() > 0);
    }

    /// Drop dead handles from one bounded window of the registry, returning
    /// `(positions visited, handles removed)`.
    pub(super) fn prune_some(&mut self, budget: usize, trace: bool) -> (usize, usize) {
        let lens = self.tracked();
        let total: usize = lens.iter().sum();
        if total == 0 {
            return (0, 0);
        }
        // Share the budget by size. An equal quarter each would spend three
        // quarters of the window on the functions, scopes and promises a program
        // barely holds, which is exactly the wrong place during a mass drop.
        let share = |len: usize| -> usize {
            if len == 0 {
                0
            } else {
                (budget.saturating_mul(len) / total).max(1)
            }
        };
        let (v0, r0) = prune_window(
            &mut self.objects,
            &mut self.prune_cursor[0],
            share(lens[0]),
            if trace {
                Some(&mut self.spare_objects)
            } else {
                None
            },
        );
        let (v1, r1) = prune_window(
            &mut self.functions,
            &mut self.prune_cursor[1],
            share(lens[1]),
            if trace {
                Some(&mut self.spare_functions)
            } else {
                None
            },
        );
        let (v2, r2) = prune_window(
            &mut self.scopes,
            &mut self.prune_cursor[2],
            share(lens[2]),
            if trace {
                Some(&mut self.spare_scopes)
            } else {
                None
            },
        );
        let (v3, r3) = prune_window(
            &mut self.promises,
            &mut self.prune_cursor[3],
            share(lens[3]),
            if trace {
                Some(&mut self.spare_promises)
            } else {
                None
            },
        );
        (v0 + v1 + v2 + v3, r0 + r1 + r2 + r3)
    }

    /// Release the handles the tick or pass removed. A dead `Weak` owns its
    /// container's allocation, so this is where the `Rc` boxes are freed and
    /// where the allocator's cost shows up.
    fn flush_spares(&mut self) {
        self.spare_objects.clear();
        self.spare_functions.clear();
        self.spare_scopes.clear();
        self.spare_promises.clear();
    }

    /// Handles the prune is behind on, from the dead fraction its last window saw:
    /// `tracked × dead_fraction`. Zero on a heap whose shells are already cleared.
    fn backlog(&self) -> usize {
        let len: usize = self.tracked().iter().sum();
        (len as f64 * self.dead_fraction) as usize
    }

    /// Positions the rotating sweep may visit in one tick.
    ///
    /// Proportional to the backlog: on a heap that dropped a million containers
    /// the sweep clears them at a few handles per allocation instead of one every
    /// few allocations, and it falls back to [`SWEEP_PER_TICK`] as soon as the
    /// windows stop finding dead handles. Capped, because this runs inside an
    /// allocation: [`super::MAX_SWEEP_PER_TICK`] positions is about a tenth of a
    /// millisecond, which bounds both the tick and the tail of a mass drop.
    fn tick_budget(&self) -> usize {
        (self.backlog() / BACKLOG_DIVISOR).clamp(SWEEP_PER_TICK, sweep_cap())
    }

    /// The periodic prune of the allocation path: the entries added since the last
    /// tick, then a rotating sweep sized by the backlog.
    ///
    /// Timed because it runs inside an allocation: the numbers are what says
    /// whether the window is small enough to live under the p99 budget.
    pub(super) fn prune_recent(&mut self) {
        let started = std::time::Instant::now();
        let recent = self.pushed;
        self.pushed = [0; 4];
        // `SF_GC_STATS=1` defers the release to the end of the tick, so the two
        // halves of the tick — the registry's walk and the allocator freeing the
        // boxes — can be timed apart. Holding it costs an extra touch per handle,
        // so the default path releases each one where it finds it.
        let trace = report_enabled();
        let mut visited = prune_tail(
            &mut self.objects,
            recent[0],
            if trace {
                Some(&mut self.spare_objects)
            } else {
                None
            },
        ) + prune_tail(
            &mut self.functions,
            recent[1],
            if trace {
                Some(&mut self.spare_functions)
            } else {
                None
            },
        ) + prune_tail(
            &mut self.scopes,
            recent[2],
            if trace {
                Some(&mut self.spare_scopes)
            } else {
                None
            },
        ) + prune_tail(
            &mut self.promises,
            recent[3],
            if trace {
                Some(&mut self.spare_promises)
            } else {
                None
            },
        );

        let (swept, removed) = self.prune_some(self.tick_budget(), trace);
        visited += swept;
        if swept > 0 {
            self.dead_fraction = removed as f64 / swept as f64;
        }

        let (nanos, scan, drop) = if trace {
            let scan = started.elapsed().as_nanos() as u64;
            let flushing = std::time::Instant::now();
            self.flush_spares();
            let drop = flushing.elapsed().as_nanos() as u64;
            (scan + drop, scan, drop)
        } else {
            (started.elapsed().as_nanos() as u64, 0, 0)
        };

        self.prune_ticks += 1;
        self.prune_visited_max = self.prune_visited_max.max(visited);
        // The split is kept for the longest tick, so the two numbers describe the
        // same allocation instead of two different ones.
        if nanos > self.prune_nanos_max {
            self.prune_nanos_max = nanos;
            self.prune_scan_nanos_max = scan;
            self.prune_drop_nanos_max = drop;
        }
        self.prune_nanos_total += nanos;
    }

    /// Handles held, dead or alive: what [`Registry::snapshot`] counts.
    fn tracked(&self) -> [usize; 4] {
        [
            self.objects.len(),
            self.functions.len(),
            self.scopes.len(),
            self.promises.len(),
        ]
    }

    /// The accounting, without pruning first: counts of *tracked* handles, which
    /// can include containers that died since their window was last visited.
    /// `stats()` is the exact one.
    pub(super) fn snapshot(&self) -> GcStats {
        GcStats {
            objects: self.objects.len(),
            functions: self.functions.len(),
            scopes: self.scopes.len(),
            promises: self.promises.len(),
            allocations: self.allocated,
            allocations_since_collect: SINCE.with(|s| s.get()),
            collections: self.collections,
            reclaimed: self.reclaimed,
            live_bytes: self.objects.len() * self.shell[0]
                + self.functions.len() * self.shell[1]
                + self.scopes.len() * self.shell[2]
                + self.promises.len() * self.shell[3],
            examined: self.examined,
            pass_nanos_last: self.pass_nanos_last,
            pass_nanos_max: self.pass_nanos_max,
        }
    }
}
