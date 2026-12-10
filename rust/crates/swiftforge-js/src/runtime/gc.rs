//! Allocation accounting and cycle collection over the reference-counted heap.
//!
//! ## Why this exists
//!
//! Every JavaScript container is `Rc`-shared — `Value::Object(Rc<RefCell<Object>>)`,
//! `Value::Function(Rc<Function>)`, `Value::Promise(Rc<RefCell<Promise>>)`, and a
//! scope is `Rc<RefCell<Scope>>`. Reference counting frees a graph only when no
//! edge survives, so a container that reaches itself is never freed. The common
//! case is a declaration bound in the scope it closes over: `function make(){
//! function C(){} }` builds `frame -> C -> closure -> frame`, and the pair
//! outlives the call. `docs/standards/js.md` records that leak, and
//! `examples/gc_probe.rs` reproduces it: 143 MB of RSS for 100 000 calls.
//!
//! This module is **step 0 and step 1** of the programme described in
//! `docs/decisions/0042-garbage-collection.md`:
//!
//! * **Step 0 — instrumentation.** Every object, user function, scope and
//!   promise the interpreter allocates is created through [`object`],
//!   [`function`], [`scope`] and [`promise`], which register a `Weak` handle in a
//!   per-thread registry and bump exact counters. [`stats`] answers live
//!   containers by kind, total allocations, collections and an estimated live
//!   byte count. This is what makes every later step measurable.
//! * **Step 1 — cycle collector.** [`collect`] reclaims reference cycles by
//!   trial deletion (Bacon–Rajan 2001), adapted to `Rc`: the registry is the
//!   candidate set, each candidate's outgoing edges are enumerated, the number of
//!   those internal edges that land on a candidate is subtracted from
//!   `Rc::strong_count`, and what remains is the candidate's **external**
//!   reference count. Everything reachable from a candidate with an external
//!   reference is live; every remaining candidate is garbage, and its outgoing
//!   edges are cleared so the `Rc` counts can fall to zero.
//!
//! It is not a tracing collector and there is no heap: the values keep living in
//! `Rc` boxes, the interpreter keeps its tree-walking evaluator, and a cycle is
//! only broken at a **safepoint** ([`collection_due`], called from the
//! interpreter between statements, at call return and at the end of a run). The
//! ordering constraint in the ADR is respected: a tracing collector waits for
//! the bytecode VM and its explicit operand stack.
//!
//! ## Roots: the prerequisite of ADR 0042 step 3
//!
//! A tracing collector cannot start from `Rc` counts: it needs to know which
//! containers the *program* still holds, and mark outward from there.
//! [`RootSet`] is that list. It holds strong references on purpose — a pass runs
//! between two points of the interpreter, and every value the interpreter still
//! needs must be alive while the pass reads its edges.
//!
//! **The interpreter fills it at every safepoint** (`Interpreter::push_roots`):
//! `global`, `this`, `module_exports`, `pending_throw`, `new_target`, the
//! built-in `eval`, the inline cache's value, the module cache's exports and the
//! values of exceptions crossing `Err(Error)`. Filling changes no collection
//! result — [`collect`] already keeps every such reference, because it is
//! counted as external — it makes the list explicit, which is what a marking
//! pass needs. What stays invisible: operand temporaries and call frames (Rust
//! locals in `eval.rs`), the microtask queue (`Microtask` is a boxed closure
//! that captures its values) and native closure captures.
//!
//! ## Why the count subtraction is sound
//!
//! A container's strong count is the sum of references that point at it. The
//! registry holds only `Weak`. During a pass the collector takes one strong
//! reference per candidate to keep it alive, but it reads every count *before*
//! that reference exists, so a candidate's count is exactly:
//!
//! ```text
//! strong = (references stored in containers this pass enumerated) + (everything else)
//! ```
//!
//! and "everything else" — a Rust local, an interpreter field, a thread-local
//! host table, a value captured by a native closure, a container the collector
//! does not enumerate — is an external reference. Erring on the side of counting
//! a reference as external leaks a cycle; erring the other way frees live data,
//! so an edge is only subtracted when it is read out of a container that is
//! itself a candidate and is stored in one of that container's own slots. Every
//! unreadable or opaque field (a native closure's captures, the function tables
//! keyed by address, generator states, the interpreter's module cache) is simply not
//! enumerated, which keeps it a root.
//!
//! ## Known limits (documented in `docs/standards/gc.md`)
//!
//! * A container that dies is only *dropped* by the collector when every edge
//!   into it can be cleared. `Rc<Function>` is immutable, so a function's
//!   `closure` edge is never cleared; it disappears when the scope that binds the
//!   function is cleared, or when the last external holder goes away.
//! * Nothing reachable only from a value the collector cannot see into (a native
//!   closure's captures, a generator state, the module cache) is collected.
//! * The collector is bounded but not incremental: a pass examines at most
//!   `SF_GC_SLICE` candidates (and prunes as many registry entries, and reads at
//!   most 16 384 slots of one container), so its pause follows that window and
//!   not the size of the heap. What it buys the bound with is coverage: a garbage
//!   cluster wider than one window is only reclaimed by [`collect`], which walks
//!   everything. Step 4 (`docs/standards/gc.md`) is what removes the window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::value::{Function, Object, Promise, Value};

use super::{Env, Scope};

mod knobs;
mod pass;
mod prune;
mod trace;

use self::knobs::{roots_probe, slice_budget, stress_enabled, threshold};
use self::pass::collect_inner;
pub use self::knobs::{set_slice, set_stress, set_threshold, tick_ceiling};
pub use self::prune::{allocated, prune_stats, reset_prune_stats, tracked, PruneStats};

/// A snapshot of the interpreter's container accounting.
#[derive(Clone, Copy, Debug, Default)]
pub struct GcStats {
    /// Live (strongly reachable by `Rc`) containers, by kind.
    pub objects: usize,
    pub functions: usize,
    pub scopes: usize,
    pub promises: usize,
    /// Containers allocated since the interpreter started.
    pub allocations: u64,
    /// Containers allocated since the last collection.
    pub allocations_since_collect: u64,
    /// Collections run on this thread.
    pub collections: u64,
    /// Containers a collection found unreachable and cleared.
    pub reclaimed: u64,
    /// `size_of` of the live containers' shells — a floor, not a full heap size:
    /// property maps, strings and element vectors are not included.
    pub live_bytes: usize,
    /// Candidates the last pass examined, and how long it took; `pass_nanos_max`
    /// is the longest pass on this thread — the pause to watch.
    pub examined: usize,
    pub pass_nanos_last: u64,
    pub pass_nanos_max: u64,
}

impl GcStats {
    pub fn pass_ms_last(&self) -> f64 {
        self.pass_nanos_last as f64 / 1e6
    }

    pub fn pass_ms_max(&self) -> f64 {
        self.pass_nanos_max as f64 / 1e6
    }
}

impl GcStats {
    pub fn containers(&self) -> usize {
        self.objects + self.functions + self.scopes + self.promises
    }
}

impl std::fmt::Display for GcStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "objects={} functions={} scopes={} promises={} live_bytes={} alloc={} \
             since_collect={} collections={} reclaimed={} examined={} \
             pass_ms_last={:.2} pass_ms_max={:.2}",
            self.objects,
            self.functions,
            self.scopes,
            self.promises,
            self.live_bytes,
            self.allocations,
            self.allocations_since_collect,
            self.collections,
            self.reclaimed,
            self.examined,
            self.pass_ms_last(),
            self.pass_ms_max(),
        )
    }
}
/// The registry. Only `Weak` handles: the interpreter's `Rc`s stay the owners.
#[derive(Default)]
struct Registry {
    objects: Vec<Weak<RefCell<Object>>>,
    functions: Vec<Weak<Function>>,
    scopes: Vec<Weak<RefCell<Scope>>>,
    promises: Vec<Weak<RefCell<Promise>>>,
    allocated: u64,
    collections: u64,
    reclaimed: u64,
    /// Start of the next bounded pass's window in the registry's virtual index
    /// space (`objects`, then `functions`, then `scopes`, then `promises`).
    cursor: usize,
    /// Candidates the last pass examined.
    examined: usize,
    /// Where the bounded prune of each vector left off.
    prune_cursor: [usize; 4],
    /// Entries pushed into each vector since the last prune. The prune visits
    /// exactly that many from the tail, so a container that dies young has its
    /// handle dropped within one tick instead of waiting for a cursor to come
    /// back around a heap of a million entries.
    pushed: [usize; 4],
    /// Dead fraction of the last rotating window, 0..1. Times the number of
    /// handles held, it is the backlog the prune is behind on, and it is what
    /// sets the size of the next window: the sweep spends in proportion to what
    /// it has to clear (see [`Registry::tick_budget`]).
    dead_fraction: f64,
    /// How long the last pass took, and the longest one on this thread.
    pass_nanos_last: u64,
    pass_nanos_max: u64,
    /// Prune ticks run since the last reset, the most positions any one visited,
    /// and how long they took. A tick runs inside the allocation that triggers
    /// it, so `prune_nanos_max` is the worst an allocation paid for the registry
    /// prune; `prune_scan_nanos_max` and `prune_drop_nanos_max` are the split of
    /// that same tick — walking the window and releasing what it found dead.
    prune_ticks: u64,
    prune_visited_max: usize,
    prune_nanos_max: u64,
    prune_nanos_total: u64,
    prune_scan_nanos_max: u64,
    prune_drop_nanos_max: u64,
    /// Handles the tick removed, held until its windows are walked so the release
    /// can be timed on its own — dropping a dead `Weak` frees the container's
    /// `Rc` box, which is the allocator's work and not the registry's. Only used
    /// under `SF_GC_STATS=1` (the extra touch costs 1–2 ns per handle); cleared by
    /// `flush_spares`, capacity reused.
    spare_objects: Vec<Weak<RefCell<Object>>>,
    spare_functions: Vec<Weak<Function>>,
    spare_scopes: Vec<Weak<RefCell<Scope>>>,
    spare_promises: Vec<Weak<RefCell<Promise>>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

thread_local! {
    /// Candidates one pass may examine. `usize::MAX` means "not read yet".
    static SLICE: Cell<usize> = const { Cell::new(usize::MAX) };
}

thread_local! {
    /// Allocations since the last collection. A `Cell`, so the safepoint check
    /// on the call path costs one read and no borrow.
    static SINCE: Cell<u64> = const { Cell::new(0) };
    /// Collect after this many allocations. `usize::MAX` means "not read yet".
    static THRESHOLD: Cell<usize> = const { Cell::new(usize::MAX) };
    /// 0 = not read yet, 1 = off, 2 = on (`SF_GC_STRESS=1`).
    static STRESS: Cell<u8> = const { Cell::new(0) };
    /// 0 = not read yet, 1 = off, 2 = on (`SF_GC_STATS=1`).
    static REPORT: Cell<u8> = const { Cell::new(0) };
    /// 0 = not read yet, 1 = adaptive, 2 = pinned by `SF_GC_THRESHOLD`.
    static FIXED: Cell<u8> = const { Cell::new(0) };
    /// Re-entrancy guard: a collection never starts inside another.
    static COLLECTING: Cell<bool> = const { Cell::new(false) };
}

/// The default collection threshold, in allocations. Small enough that the leak
/// probe collects a handful of times over 100 000 calls, large enough that the
/// pass is amortised on a page: `SF_GC_THRESHOLD` overrides it.
const MIN_THRESHOLD: usize = 10_000;
/// Upper bound: a pass costs one walk of the live set, so the live set decides
/// how often it runs, but never less than this many allocations.
const MAX_THRESHOLD: usize = 100_000;

/// Candidates one bounded pass examines. A pass is linear in that number, not in
/// the size of the heap, which is what bounds the pause; the whole heap is
/// covered over consecutive passes. `SF_GC_SLICE` overrides it.
const DEFAULT_SLICE: usize = 20_000;

/// Dead handles are pruned this often (in allocations), independently of a
/// collection: a `Weak` keeps its container's memory reserved until it is
/// dropped, and a container shell is a few hundred bytes, so leaving 50 000 dead
/// handles behind is megabytes of RSS for nothing. Each tick visits the entries
/// added since the previous one plus [`SWEEP_PER_TICK`] from the rotating cursor,
/// so the cost is one `Weak::strong_count` per allocation at worst, whatever the
/// size of the registry. The tail batch is what a tick costs when nothing is
/// dead, and at 4 096 it alone floored the tick at 0.12–0.14 ms — above the
/// ~0.1 ms budget — so the tick is eight times more frequent and visits an eighth
/// as many new handles each time.
const PRUNE_EVERY: u64 = 512;

/// Positions the periodic prune visits from the rotating cursor when it has no
/// backlog, so a container that dies long after it was allocated is still reached.
/// A quarter position per allocation divided into a tick, so making the tick more
/// frequent does not multiply the sweep work a steady heap pays.
const SWEEP_PER_TICK: usize = 128;

/// The rotating window grows with `backlog / BACKLOG_DIVISOR`, i.e. it spends in
/// proportion to what it is behind on. Four, so a backlog is cleared in a few
/// ticks rather than decaying by an eighth each time.
const BACKLOG_DIVISOR: usize = 4;

/// Most positions the rotating sweep visits in one tick, on top of the tail's
/// [`PRUNE_EVERY`]. This runs inside an allocation, so the cap is what keeps a
/// mass drop from turning into a pause. Measured with `gc_probe drop 1000000`
/// (`SF_GC_THRESHOLD=1000000000`, no passes): the tick visits 4 096 sweep
/// positions plus at most 512 tail ones and averages ~0.1 ms (stable: 3.9 µs),
/// and a million dropped handles clear in ~80 000 allocations. At 8 192 the tick
/// averages ~185 µs and clears in 40 000; at 2 048 it averages ~47 µs and needs
/// 140 000. `SF_GC_SWEEP` overrides it.
const MAX_SWEEP_PER_TICK: usize = 4_096;

/// Whether a safepoint should collect now. One borrowed-free read on the hot
/// path: three `Cell`s and a comparison.
#[inline]
pub(crate) fn collection_due() -> bool {
    if COLLECTING.with(|c| c.get()) {
        return false;
    }
    if stress_enabled() {
        return true;
    }
    SINCE.with(|s| s.get()) >= threshold() as u64
}

fn register(f: impl FnOnce(&mut Registry)) {
    let since = SINCE.with(|s| {
        let n = s.get() + 1;
        s.set(n);
        n
    });
    REGISTRY.with(|cell| {
        if let Ok(mut reg) = cell.try_borrow_mut() {
            reg.allocated += 1;
            f(&mut reg);
            if since % PRUNE_EVERY == 0 {
                // Bounded: visiting the whole registry on an allocation would make
                // the cost of an allocation grow with the size of the heap.
                reg.prune_recent();
            }
        }
    });
}

/// Allocate an object and register it as a collection candidate.
pub(crate) fn object(o: Object) -> Rc<RefCell<Object>> {
    let rc = Rc::new(RefCell::new(o));
    register(|reg| {
        reg.objects.push(Rc::downgrade(&rc));
        reg.pushed[0] += 1;
    });
    rc
}

/// Allocate a function and register it as a collection candidate. Native
/// functions are leaves; registering them costs one `Weak` and makes the live
/// count complete.
pub(crate) fn function(f: Function) -> Rc<Function> {
    let rc = Rc::new(f);
    register(|reg| {
        reg.functions.push(Rc::downgrade(&rc));
        reg.pushed[1] += 1;
    });
    rc
}

/// Allocate a scope and register it as a collection candidate.
pub(crate) fn scope(s: Scope) -> Env {
    let rc = Rc::new(RefCell::new(s));
    register(|reg| {
        reg.scopes.push(Rc::downgrade(&rc));
        reg.pushed[2] += 1;
    });
    rc
}

/// Allocate a promise and register it as a collection candidate.
pub(crate) fn promise(p: Promise) -> Rc<RefCell<Promise>> {
    let rc = Rc::new(RefCell::new(p));
    register(|reg| {
        reg.promises.push(Rc::downgrade(&rc));
        reg.pushed[3] += 1;
    });
    rc
}

/// Visit at most `budget` live-or-dead handles of `v` from `cursor`, dropping the
/// ones whose container is gone, and leave `cursor` where the visit stopped.
///
/// Dropping a dead handle is the only way a container's memory comes back (a live
/// Prune dead handles and report the current accounting.
pub fn stats() -> GcStats {
    REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        reg.prune();
        GcStats {
            objects: reg.objects.len(),
            functions: reg.functions.len(),
            scopes: reg.scopes.len(),
            promises: reg.promises.len(),
            allocations: reg.allocated,
            allocations_since_collect: SINCE.with(|s| s.get()),
            collections: reg.collections,
            reclaimed: reg.reclaimed,
            live_bytes: reg.objects.len() * std::mem::size_of::<Object>()
                + reg.functions.len() * std::mem::size_of::<Function>()
                + reg.scopes.len() * std::mem::size_of::<Scope>()
                + reg.promises.len() * std::mem::size_of::<Promise>(),
            examined: reg.examined,
            pass_nanos_last: reg.pass_nanos_last,
            pass_nanos_max: reg.pass_nanos_max,
        }
    })
}

/// The roots a tracing collector must start from.
///
/// Push what the interpreter still needs before a safepoint and clear it after:
/// every container the set holds is a root, and a cycle that only the set holds
/// survives a pass (see `a_cycle_rooted_by_the_set_survives_until_the_set_clears_it`).
///
/// `Interpreter::push_roots` fills it before a pass and clears it after, so the
/// cycle collector and a future marking pass agree on what the program holds.
/// The values are strong on purpose: a pass reads their edges, so they must
/// outlive it.
#[derive(Default)]
pub struct RootSet {
    scopes: Vec<Env>,
    values: Vec<Value>,
}

impl RootSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep a scope, and everything it reaches, alive across a pass.
    pub fn push_scope(&mut self, env: &Env) {
        self.scopes.push(env.clone());
    }

    /// Keep a value alive across a pass. A primitive owns nothing, so it is
    /// pushed and enumerated as a root that reaches no container.
    pub fn push_value(&mut self, value: &Value) {
        self.values.push(value.clone());
    }

    /// Drop every root: the next pass may reclaim what only they held.
    pub fn clear(&mut self) {
        self.scopes.clear();
        self.values.clear();
    }

    /// Roots held, primitives included.
    pub fn len(&self) -> usize {
        self.scopes.len() + self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty() && self.values.is_empty()
    }

    pub fn scopes(&self) -> &[Env] {
        &self.scopes
    }

    pub fn values(&self) -> &[Value] {
        &self.values
    }
}

/// The containers a set roots, as a collector's mark phase would see them. Every
/// root is returned once per kind and address, so a value held twice is one
/// container.
pub fn rooted_containers(set: &RootSet) -> usize {
    let mut ids = Vec::with_capacity(set.len());
    enumerate_roots(set, &mut ids);
    ids.sort_unstable_by_key(|id| (id.kind as u8, id.ptr));
    ids.dedup();
    ids.len()
}

/// Push every container `set` roots onto a worklist. This is the entry point a
/// tracing collector will call before marking; it stays private because a
/// `NodeId` is an in-pass identity and not part of the crate's surface.
fn enumerate_roots(set: &RootSet, out: &mut Vec<trace::NodeId>) {
    for env in &set.scopes {
        out.push(trace::NodeId::of_env(env));
    }
    for value in &set.values {
        if let Some(id) = trace::NodeId::of_value(value) {
            out.push(id);
        }
    }
}

/// Print what a safepoint rooted, when `SF_GC_ROOTS=1`. One line per pass, so a
/// run shows the root count growing with the program and not with the heap.
pub(crate) fn report_roots(set: &RootSet) {
    if roots_probe() {
        eprintln!(
            "GC roots: scopes={} values={} containers={}",
            set.scopes().len(),
            set.values().len(),
            rooted_containers(set)
        );
    }
}

/// Run one collection pass, returning the accounting afterwards.
///
/// Safe to call anywhere: every container the caller still holds a value of is an
/// external reference and is therefore kept.
pub fn collect() -> GcStats {
    collect_inner(None)
}

/// One pass over a window of the live set: at most the slice budget of
/// candidates are examined, and the cursor moves so consecutive passes cover the
/// whole heap in turn. This is what the interpreter's safepoints run.
///
/// A bounded pass is safe for the same reason a full one is: a candidate is
/// garbage only when its `Rc` count is *exactly* the number of edges the pass
/// read inside the window. Any reference from outside the window — another
/// candidate left for a later pass, a Rust frame, a host table — raises the
/// count above that, and the candidate is kept. What a bounded pass cannot
/// prove is a garbage cluster that does not fit in one window: as long as one of
/// its containers is outside the window, no container of it is collected. That
/// is the documented cost of the bound; `collect()` (an explicit host request)
/// still walks everything.
pub fn collect_slice() -> GcStats {
    collect_inner(Some(slice_budget()))
}

#[cfg(test)]
mod root_tests {
    use super::*;

    /// Why: ADR 0042 step 3 replaces the count-subtraction guess with a real root
    /// list. A cycle that only the root set holds is not garbage, and it is
    /// garbage as soon as the set drops it.
    #[test]
    fn a_cycle_rooted_by_the_set_survives_until_the_set_clears_it() {
        let base = stats().objects;
        let mut roots = RootSet::new();
        {
            let a = object(Object::new("A"));
            let b = object(Object::new("B"));
            a.borrow_mut().set("b", Value::Object(b.clone()));
            b.borrow_mut().set("a", Value::Object(a.clone()));
            roots.push_value(&Value::Object(a));
        }
        let _ = collect();
        assert_eq!(
            stats().objects,
            base + 2,
            "a cycle the root set holds was collected"
        );
        roots.clear();
        let _ = collect();
        assert_eq!(
            stats().objects,
            base,
            "the cycle was not reclaimed once the set dropped it"
        );
    }

    /// Why: a mark phase starts from distinct containers, not from references.
    /// The same object pushed twice is one root, and an empty set is no root.
    #[test]
    fn every_root_container_is_counted_once() {
        let mut roots = RootSet::new();
        let value = Value::Object(object(Object::new("A")));
        roots.push_value(&value);
        roots.push_value(&value);
        roots.push_scope(&super::Scope::new(None));
        roots.push_value(&Value::Number(1.0));
        assert_eq!(roots.len(), 4, "every pushed root is kept");
        assert_eq!(rooted_containers(&roots), 2, "one object and one scope");
        roots.clear();
        assert!(roots.is_empty());
        assert_eq!(rooted_containers(&roots), 0);
    }

    /// Why: the interpreter's roots are scopes. A cycle a scope binds is live
    /// for as long as the interpreter can still name that scope, and garbage one
    /// scope drop later.
    #[test]
    fn an_env_pushed_as_a_root_keeps_the_cycle_it_binds() {
        let base = stats().objects;
        let env = super::Scope::new(None);
        let a = object(Object::new("A"));
        a.borrow_mut().set("self", Value::Object(a.clone()));
        env.borrow_mut()
            .define("a".to_string(), Value::Object(a.clone()));
        drop(a);
        let mut roots = RootSet::new();
        roots.push_scope(&env);
        let _ = collect();
        assert_eq!(
            stats().objects,
            base + 1,
            "a cycle bound in a rooted env was collected"
        );
        roots.clear();
        drop(env);
        let _ = collect();
        assert_eq!(stats().objects, base, "the cycle outlived its only root");
    }

    /// Why: a root set nobody fills is the same as no root set. A safepoint must
    /// hand the interpreter's own state to the pass, and drop it afterwards so a
    /// later pass can reclaim what the program released.
    #[test]
    fn a_safepoint_roots_the_interpreter_state_and_clears_it() {
        struct NoCtx;
        impl crate::Context for NoCtx {
            fn get_global(&self, _name: &str) -> Option<Value> {
                None
            }
            fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
                None
            }
            fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
                false
            }
            fn call_method(
                &self,
                _this: &Value,
                _method: &str,
                _args: Vec<Value>,
            ) -> Option<crate::Result<Value>> {
                None
            }
        }
        let ctx = NoCtx;
        let mut interp = crate::Interpreter::new(&ctx);
        interp.push_roots();
        assert_eq!(
            interp.roots.scopes().len(),
            1,
            "the global scope is not a root"
        );
        assert!(
            rooted_containers(&interp.roots) >= 1,
            "no container is rooted"
        );
        assert!(interp.roots.values().len() >= 1, "no built-in value is rooted");
        let _ = interp.collect_garbage();
        assert!(interp.roots.is_empty(), "the root set outlived the pass");
    }

    /// Why: an empty set is the state a host that pushes nothing leaves, and it
    /// must change nothing about collection.
    #[test]
    fn an_empty_root_set_leaves_collection_alone() {
        let before = stats().allocations;
        let _ = collect();
        assert_eq!(stats().allocations, before);
        assert_eq!(rooted_containers(&RootSet::new()), 0);
    }
}
