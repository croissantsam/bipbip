//! One collection pass: gather the window, count the internal edges, mark what
//! is externally referenced, and sweep the rest (ADR 0042, step 1).
//!
//! A pass never frees anything it cannot prove unreachable: an unreadable borrow
//! or a container with more slots than the cap contributes no edge, which keeps
//! its targets rooted.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::value::{Object, Promise, Value};

use super::super::Env;
use super::knobs::{pass_log_nanos, report_enabled};
use super::trace::{Kind, NodeId, Slot, MAX_EDGES_PER_NODE};
use super::{
    stats, GcStats, COLLECTING, FIXED, MAX_THRESHOLD, MIN_THRESHOLD, REGISTRY, SINCE, THRESHOLD,
};
#[cfg(target_os = "macos")]
use super::knobs::cpuclock;

/// Clear a dead object's slots. The taken maps drop outside the borrow, so the
/// containers they reach can be freed without re-entering this object.
fn sweep_object(rc: &Rc<RefCell<Object>>) {
    let Ok(mut o) = rc.try_borrow_mut() else { return };
    let props = std::mem::take(&mut o.props);
    let getters = std::mem::take(&mut o.getters);
    let setters = std::mem::take(&mut o.setters);
    let elements = std::mem::take(&mut o.elements);
    o.order.clear();
    o.proto = None;
    o.boxed = None;
    o.proxy = None;
    o.assign_hook = None;
    drop(o);
    drop(props);
    drop(getters);
    drop(setters);
    drop(elements);
}

/// Clear a dead scope: its bindings, its parent link and a materialised
/// `arguments` list. This is the edge that breaks `frame -> function -> closure`.
fn sweep_scope(rc: &Env) {
    let Ok(mut s) = rc.try_borrow_mut() else { return };
    let vars = std::mem::take(&mut s.vars);
    let args = s.args.take();
    let parent = s.parent.take();
    drop(s);
    drop(vars);
    drop(args);
    drop(parent);
}

fn sweep_promise(rc: &Rc<RefCell<Promise>>) {
    let Ok(mut p) = rc.try_borrow_mut() else { return };
    let reactions = std::mem::take(&mut p.reactions);
    let props = std::mem::take(&mut p.props);
    p.value = Value::Undefined;
    drop(p);
    drop(reactions);
    drop(props);
}

pub(super) fn collect_inner(budget: Option<usize>) -> GcStats {
    if COLLECTING.replace(true) {
        // A collection is already running (it cannot start from here in
        // practice, but a drop hook could ask). Do not re-enter.
        return stats();
    }
    let started = std::time::Instant::now();
    // Phase split for `SF_GC_PASS_LOG`: snapshot, edges, mark, sweep, release,
    // finish. Off by default (one branch per phase, no clock read).
    let slow_log = pass_log_nanos();
    let mut phase_ms = [0f64; 6];
    #[cfg(feature = "count-alloc")]
    let allocs_start = crate::alloc_count::calls();
    #[cfg(target_os = "macos")]
    let cpu_start = if slow_log.is_some() { cpuclock::now() } else { 0 };
    let mut last = started;
    macro_rules! lap {
        ($i:expr) => {
            if slow_log.is_some() {
                let now = std::time::Instant::now();
                phase_ms[$i] = (now - last).as_secs_f64() * 1e3;
                last = now;
            }
        };
    }

    // 1. Candidates: the registered containers that are still strong, with the
    //    count read *before* this pass takes a reference of its own. A bounded
    //    pass takes the next window of the registry (`cursor`), so a heap of a
    //    million containers costs the same per pass as a heap of twenty
    //    thousand — spread over as many passes.
    let mut candidates: Vec<(NodeId, usize, Slot)> = Vec::new();
    let mut examined = 0usize;
    let mut total_containers = 0usize;
    REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        // A full collection may walk the heap (the host asked for it); a bounded
        // pass prunes a window, so its cost follows the window and not the heap.
        match budget {
            Some(window) => {
                reg.prune_some(window.min(64 * 1024), false);
            }
            None => reg.prune(),
        }
        reg.collections += 1;
        SINCE.with(|s| s.set(0));

        let lens = [
            reg.objects.len(),
            reg.functions.len(),
            reg.scopes.len(),
            reg.promises.len(),
        ];
        let total: usize = lens.iter().sum();
        if total == 0 {
            reg.cursor = 0;
            reg.examined = 0;
            return;
        }
        total_containers = total;
        let window = budget.unwrap_or(total).min(total);
        let start = if window == total { 0 } else { reg.cursor % total };
        reg.cursor = if window == total { 0 } else { (start + window) % total };
        reg.examined = window;
        examined = window;

        // The window is up to two intervals of the registry's virtual index
        // space, because it wraps.
        let end = start + window;
        let mut spans: [Vec<(usize, usize)>; 4] = Default::default();
        let mut base = 0usize;
        for (kind, len) in lens.iter().enumerate() {
            for (lo, hi) in [(start, end.min(total)), (0, end.saturating_sub(total))] {
                if lo >= hi {
                    continue;
                }
                let a = lo.max(base);
                let b = hi.min(base + len);
                if a < b {
                    spans[kind].push((a - base, b - base));
                }
            }
            base += len;
        }

        for (lo, hi) in &spans[0] {
            for w in &reg.objects[*lo..*hi] {
                let strong = w.strong_count();
                if let Some(rc) = w.upgrade() {
                    let id = NodeId {
                        kind: Kind::Object,
                        ptr: Rc::as_ptr(&rc) as usize,
                    };
                    candidates.push((id, strong, Slot::Object(rc)));
                }
            }
        }
        for (lo, hi) in &spans[1] {
            for w in &reg.functions[*lo..*hi] {
                let strong = w.strong_count();
                if let Some(rc) = w.upgrade() {
                    let id = NodeId {
                        kind: Kind::Function,
                        ptr: Rc::as_ptr(&rc) as usize,
                    };
                    candidates.push((id, strong, Slot::Function(rc)));
                }
            }
        }
        for (lo, hi) in &spans[2] {
            for w in &reg.scopes[*lo..*hi] {
                let strong = w.strong_count();
                if let Some(rc) = w.upgrade() {
                    let id = NodeId::of_env(&rc);
                    candidates.push((id, strong, Slot::Scope(rc)));
                }
            }
        }
        for (lo, hi) in &spans[3] {
            for w in &reg.promises[*lo..*hi] {
                let strong = w.strong_count();
                if let Some(rc) = w.upgrade() {
                    let id = NodeId {
                        kind: Kind::Promise,
                        ptr: Rc::as_ptr(&rc) as usize,
                    };
                    candidates.push((id, strong, Slot::Promise(rc)));
                }
            }
        }
    });

    lap!(0);
    if candidates.is_empty() {
        // The registry was pruned above: the snapshot is what a pass reports.
        COLLECTING.set(false);
        return REGISTRY.with(|cell| cell.borrow().snapshot());
    }

    // 2. Trial deletion: enumerate edges, then subtract the internal ones.
    //    One identity lookup per edge target, then dense vectors: a pass is
    //    linear in the live set, so it is kept free of per-node hashing.
    let mut index: HashMap<NodeId, u32> = HashMap::with_capacity(candidates.len());
    for (i, (id, _, _)) in candidates.iter().enumerate() {
        index.insert(*id, i as u32);
    }
    //    The edges are one flat buffer in CSR order: `offsets[i]..offsets[i + 1]`
    //    is candidate `i`'s slice. A pass allocates it once instead of one `Vec`
    //    per candidate (5 211 of them on the leak probe), and the scratch that
    //    `Slot::edges` fills is reused across candidates.
    let mut offsets: Vec<u32> = Vec::with_capacity(candidates.len() + 1);
    offsets.push(0);
    let mut flat: Vec<u32> = Vec::with_capacity(candidates.len());
    let mut incoming: Vec<u32> = vec![0; candidates.len()];
    let mut scratch: Vec<NodeId> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    for (_, _, slot) in &candidates {
        scratch.clear();
        slot.edges(&mut scratch, &mut values, MAX_EDGES_PER_NODE);
        // A container with more slots than the cap contributes no edge at all:
        // everything it points at stays rooted, which is the safe direction.
        if scratch.len() < MAX_EDGES_PER_NODE {
            for target in &scratch {
                if let Some(i) = index.get(target) {
                    incoming[*i as usize] += 1;
                    flat.push(*i);
                }
            }
        }
        offsets.push(flat.len() as u32);
    }
    drop(index);
    drop(scratch);
    lap!(1);

    // 3. Roots: a candidate whose strong count is not exactly accounted for by
    //    the internal edges just counted has an external reference (a Rust
    //    frame, a host table, a native closure). A count that came out lower
    //    than the internal edges — a slot read twice, an unreadable borrow — is
    //    treated as rooted rather than trusted.
    let mut marked = vec![false; candidates.len()];
    let mut stack: Vec<u32> = Vec::new();
    for (i, (_, strong, _)) in candidates.iter().enumerate() {
        if *strong != incoming[i] as usize {
            marked[i] = true;
            stack.push(i as u32);
        }
    }
    while let Some(i) = stack.pop() {
        let lo = offsets[i as usize] as usize;
        let hi = offsets[i as usize + 1] as usize;
        for target in &flat[lo..hi] {
            if !marked[*target as usize] {
                marked[*target as usize] = true;
                stack.push(*target);
            }
        }
    }
    lap!(2);

    // 4. Sweep: clear the edges of everything unreachable from an external
    //    reference, so its `Rc` counts can reach zero.
    let mut reclaimed = 0u64;
    for (i, (_, _, slot)) in candidates.iter().enumerate() {
        if marked[i] {
            continue;
        }
        reclaimed += 1;
        match slot {
            // `Rc<Function>` is immutable: nothing to clear. A dead function
            // goes when the scope that binds it is cleared (or when its last
            // external holder releases it).
            Slot::Function(_) => {}
            Slot::Object(rc) => sweep_object(rc),
            Slot::Scope(rc) => sweep_scope(rc),
            Slot::Promise(rc) => sweep_promise(rc),
        }
    }
    lap!(3);

    // Drop the pass's own references last, so a freed cluster does not pull a
    // container out from under the sweep.
    drop(candidates);
    drop(flat);
    drop(offsets);
    drop(marked);
    drop(stack);
    lap!(4);

    // Drop the handles of everything this pass freed: a full pass prunes the
    // registry, a bounded pass prunes as much as it examined, so the work stays
    // proportional to the window. Both are charged to the pass (it is work).
    let full_pass = examined >= total_containers.max(1);
    let after = REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        if full_pass {
            reg.prune();
        } else {
            reg.prune_some(examined, false);
        }
        reg.reclaimed += reclaimed;
        reg.pass_nanos_last = started.elapsed().as_nanos() as u64;
        reg.pass_nanos_max = reg.pass_nanos_max.max(reg.pass_nanos_last);
        reg.examined = examined;
        reg.snapshot()
    });
    COLLECTING.set(false);
    if FIXED.with(|f| f.get()) != 2 {
        let next = after.containers().clamp(MIN_THRESHOLD, MAX_THRESHOLD);
        THRESHOLD.with(|t| t.set(next));
    }
    if report_enabled() {
        eprintln!("SF_GC_STATS collect: {after} (reclaimed {reclaimed})");
    }
    if let Some(limit) = slow_log {
        lap!(5);
        let total = started.elapsed().as_nanos() as u64;
        if total >= limit {
            #[cfg(target_os = "macos")]
            let cpu_ms = (cpuclock::now().saturating_sub(cpu_start)) as f64 / 1e6;
            #[cfg(not(target_os = "macos"))]
            let cpu_ms = 0.0f64;
            #[cfg(feature = "count-alloc")]
            let counted = format!(
                " allocs={}",
                crate::alloc_count::calls().saturating_sub(allocs_start)
            );
            #[cfg(not(feature = "count-alloc"))]
            let counted = String::new();
            eprintln!(
                "SF_GC_PASS slow {:.2} ms cpu={cpu_ms:.2}{counted}: examined={examined} \
                 reclaimed={reclaimed} snapshot={:.2} edges={:.2} mark={:.2} sweep={:.2} \
                 release={:.2} finish={:.2}",
                total as f64 / 1e6,
                phase_ms[0],
                phase_ms[1],
                phase_ms[2],
                phase_ms[3],
                phase_ms[4],
                phase_ms[5]
            );
        }
    }
    after
}
