//! Allocation accounting and cycle collection over a reference-counted heap
//! (ADR 0042, ADR 0073).
//!
//! The collector owns the registry, the trial-deletion pass and the prune. It
//! reads a container only through [`GcNode`]: the edge list and the clear
//! operation belong to the interpreter. This crate names no `Value`, no `Env`
//! and no interpreter, so `swiftforge-js` depends on it and the edge points one
//! way. The interpreter implements [`GcCell`] for its celled containers
//! (`Object`, `Scope`, `Promise`) and [`GcNode`] for `Function`.
//!
//! ## Why the collector exists
//!
//! Every JavaScript container is `Rc`-shared, and reference counting frees a
//! graph only when no edge survives. A container that reaches itself is never
//! freed. The collector reclaims those cycles by trial deletion
//! (Bacon–Rajan 2001): the registry is the candidate set, each candidate's
//! outgoing edges are enumerated, the internal edges are subtracted from
//! `Rc::strong_count`, and what remains is the external count. Everything
//! reachable from a candidate with an external reference is live; every
//! remaining candidate is garbage, and its edges are cleared so its `Rc` count
//! can fall to zero.
//!
//! It is not a tracing collector and there is no heap: the values keep living in
//! `Rc` boxes, and a cycle is only broken at a safepoint the interpreter calls.
//!
//! ## Soundness
//!
//! A container's strong count is the sum of references that point at it. The
//! registry holds only `Weak`. During a pass the collector takes one strong
//! reference per candidate to keep it alive, but it reads every count *before*
//! that reference exists. An unreadable or opaque field contributes no edge,
//! which keeps its target rooted: erring on the side of a leak, never a
//! use-after-free.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub mod knobs;
mod pass;
mod prune;

pub use self::knobs::{set_slice, set_stress, set_threshold, tick_ceiling};
pub use self::prune::{allocated, prune_stats, reset_prune_stats, tracked, PruneStats};

/// Which kind of container a candidate is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NodeKind {
    Object,
    Function,
    Scope,
    Promise,
}

/// A container's identity during one pass: its kind and its allocation address.
///
/// The address is only used inside one pass, while every candidate is held alive
/// by the collector, so it cannot be confused with a container allocated later.
/// Language-level identity (the inline cache, `===`) is the interpreter's own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId {
    pub kind: NodeKind,
    pub ptr: usize,
}

/// A container the collector can enumerate and clear.
///
/// The registry holds `Weak<dyn GcNode>`. A celled container implements
/// [`GcCell`], and the blanket impl below makes its `RefCell` a `GcNode`;
/// `Function` implements this trait directly because it is shared without a cell.
pub trait GcNode {
    /// Every container this one holds a strong reference to, at most `limit`.
    ///
    /// A borrow that fails contributes no edge, which keeps the target alive: the
    /// safe direction.
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize);

    /// Clear the slots of a container a pass found unreachable.
    fn clear(&self);
}

/// The interpreter's half of a celled container: read its edges, clear its
/// slots when the collector proves it dead.
pub trait GcCell {
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize);
    fn clear(&mut self);
}

impl<T: GcCell> GcNode for RefCell<T> {
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize) {
        if let Ok(v) = self.try_borrow() {
            v.edges(out, limit);
        }
    }

    fn clear(&self) {
        if let Ok(mut v) = self.try_borrow_mut() {
            v.clear();
        }
    }
}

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
    objects: Vec<Weak<dyn GcNode>>,
    functions: Vec<Weak<dyn GcNode>>,
    scopes: Vec<Weak<dyn GcNode>>,
    promises: Vec<Weak<dyn GcNode>>,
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
    /// it has to clear (see `Registry::tick_budget`).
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
    /// `size_of` of each kind's shell, set by the allocation funnel.
    shell: [usize; 4],
    /// Handles the tick removed, held until its windows are walked so the release
    /// can be timed on its own — dropping a dead `Weak` frees the container's
    /// `Rc` box, which is the allocator's work and not the registry's. Only used
    /// under `SF_GC_STATS=1` (the extra touch costs 1–2 ns per handle); cleared by
    /// `flush_spares`, capacity reused.
    spare_objects: Vec<Weak<dyn GcNode>>,
    spare_functions: Vec<Weak<dyn GcNode>>,
    spare_scopes: Vec<Weak<dyn GcNode>>,
    spare_promises: Vec<Weak<dyn GcNode>>,
}

impl Registry {
    fn push(&mut self, kind: NodeKind, handle: Weak<dyn GcNode>, shell: usize) {
        let index = match kind {
            NodeKind::Object => {
                self.objects.push(handle);
                0
            }
            NodeKind::Function => {
                self.functions.push(handle);
                1
            }
            NodeKind::Scope => {
                self.scopes.push(handle);
                2
            }
            NodeKind::Promise => {
                self.promises.push(handle);
                3
            }
        };
        self.pushed[index] += 1;
        self.shell[index] = shell;
    }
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
/// size of the registry.
const PRUNE_EVERY: u64 = 512;

/// Positions the periodic prune visits from the rotating cursor when it has no
/// backlog, so a container that dies long after it was allocated is still reached.
const SWEEP_PER_TICK: usize = 128;

/// The rotating window grows with `backlog / BACKLOG_DIVISOR`, i.e. it spends in
/// proportion to what it is behind on.
const BACKLOG_DIVISOR: usize = 4;

/// Most positions the rotating sweep visits in one tick, on top of the tail's
/// [`PRUNE_EVERY`]. This runs inside an allocation, so the cap is what keeps a
/// mass drop from turning into a pause. `SF_GC_SWEEP` overrides it.
const MAX_SWEEP_PER_TICK: usize = 4_096;

/// Slots of one container the pass reads. Past it the container contributes no
/// edge (everything it points at stays rooted) so a single huge array cannot
/// make one pass unbounded.
pub(crate) const MAX_EDGES_PER_NODE: usize = 16_384;

thread_local! {
    /// The optional allocation counter the `count-alloc` probe installs.
    static ALLOC_COUNTER: Cell<Option<fn() -> u64>> = const { Cell::new(None) };
}

/// Install the allocation counter a `count-alloc` probe reports in the pass log.
pub fn set_alloc_counter(counter: fn() -> u64) {
    ALLOC_COUNTER.with(|c| c.set(Some(counter)));
}

pub(crate) fn alloc_calls() -> Option<u64> {
    ALLOC_COUNTER.with(|c| c.get().map(|f| f()))
}

/// Whether a safepoint should collect now. One borrowed-free read on the hot
/// path: three `Cell`s and a comparison.
pub fn collection_due() -> bool {
    if COLLECTING.with(|c| c.get()) {
        return false;
    }
    if knobs::stress_enabled() {
        return true;
    }
    SINCE.with(|s| s.get()) >= knobs::threshold() as u64
}

fn register<T: GcNode + 'static>(rc: &Rc<T>, kind: NodeKind, shell: usize) {
    let handle: Weak<dyn GcNode> = {
        let node: Rc<dyn GcNode> = rc.clone();
        Rc::downgrade(&node)
    };
    let since = SINCE.with(|s| {
        let n = s.get() + 1;
        s.set(n);
        n
    });
    REGISTRY.with(|cell| {
        if let Ok(mut reg) = cell.try_borrow_mut() {
            reg.allocated += 1;
            reg.push(kind, handle, shell);
            if since % PRUNE_EVERY == 0 {
                // Bounded: visiting the whole registry on an allocation would make
                // the cost of an allocation grow with the size of the heap.
                reg.prune_recent();
            }
        }
    });
}

fn celled<T: GcCell + 'static>(value: T, kind: NodeKind) -> Rc<RefCell<T>> {
    let rc = Rc::new(RefCell::new(value));
    register(&rc, kind, std::mem::size_of::<T>());
    rc
}

/// Allocate an object and register it as a collection candidate.
pub fn object<T: GcCell + 'static>(o: T) -> Rc<RefCell<T>> {
    celled(o, NodeKind::Object)
}

/// Allocate a scope and register it as a collection candidate.
pub fn scope<T: GcCell + 'static>(s: T) -> Rc<RefCell<T>> {
    celled(s, NodeKind::Scope)
}

/// Allocate a promise and register it as a collection candidate.
pub fn promise<T: GcCell + 'static>(p: T) -> Rc<RefCell<T>> {
    celled(p, NodeKind::Promise)
}

/// Allocate a function and register it as a collection candidate. Native
/// functions are leaves; registering them costs one `Weak` and makes the live
/// count complete.
pub fn function<T: GcNode + 'static>(f: T) -> Rc<T> {
    let rc = Rc::new(f);
    register(&rc, NodeKind::Function, std::mem::size_of::<T>());
    rc
}

/// Prune dead handles and report the current accounting.
pub fn stats() -> GcStats {
    REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        reg.prune();
        reg.snapshot()
    })
}

/// Run one collection pass, returning the accounting afterwards.
///
/// Safe to call anywhere: every container the caller still holds a value of is an
/// external reference and is therefore kept.
pub fn collect() -> GcStats {
    pass::collect_inner(None)
}

/// One pass over a window of the live set: at most the slice budget of
/// candidates are examined, and the cursor moves so consecutive passes cover the
/// whole heap in turn. This is what the interpreter's safepoints run.
pub fn collect_slice() -> GcStats {
    pass::collect_inner(Some(knobs::slice_budget()))
}
