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
//! keyed by address, generator states, `MODULE_CACHE`) is simply not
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
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::value::{Function, Object, Promise, Value};

use super::{Env, Scope};

/// Which kind of container a candidate is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Object,
    Function,
    Scope,
    Promise,
}

/// A container's identity during one pass: its kind and its allocation address.
///
/// The address is only ever used inside a single pass, while every candidate is
/// held alive by the collector, so it cannot be confused with the address of a
/// container allocated later. Object identity for the language and the inline
/// cache stays `Object::uid`, as the ADR requires.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct NodeId {
    kind: Kind,
    ptr: usize,
}

impl NodeId {
    fn of_value(v: &Value) -> Option<NodeId> {
        Some(match v {
            Value::Object(o) => NodeId {
                kind: Kind::Object,
                ptr: Rc::as_ptr(o) as usize,
            },
            Value::Function(f) => NodeId {
                kind: Kind::Function,
                ptr: Rc::as_ptr(f) as usize,
            },
            Value::Promise(p) => NodeId {
                kind: Kind::Promise,
                ptr: Rc::as_ptr(p) as usize,
            },
            _ => return None,
        })
    }

    fn of_env(env: &Env) -> NodeId {
        NodeId {
            kind: Kind::Scope,
            ptr: Rc::as_ptr(env) as usize,
        }
    }
}

/// One live candidate, held alive for the duration of a pass.
enum Slot {
    Object(Rc<RefCell<Object>>),
    Function(Rc<Function>),
    Scope(Env),
    Promise(Rc<RefCell<Promise>>),
}

fn push_value(v: &Value, out: &mut Vec<NodeId>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    if let Some(id) = NodeId::of_value(v) {
        out.push(id);
    }
}

impl Slot {
    fn id(&self) -> NodeId {
        match self {
            Slot::Object(rc) => NodeId {
                kind: Kind::Object,
                ptr: Rc::as_ptr(rc) as usize,
            },
            Slot::Function(rc) => NodeId {
                kind: Kind::Function,
                ptr: Rc::as_ptr(rc) as usize,
            },
            Slot::Scope(rc) => NodeId::of_env(rc),
            Slot::Promise(rc) => NodeId {
                kind: Kind::Promise,
                ptr: Rc::as_ptr(rc) as usize,
            },
        }
    }

    /// Every container this one holds a strong reference to, at most `limit` of
    /// them.
    ///
    /// A borrow that fails (a container mutably borrowed right now) contributes
    /// no edges, which understates internal references and therefore keeps the
    /// target alive: the safe direction. Exceeding `limit` is reported by the
    /// caller as "no edges" (see `collect_inner`), which is the same safe
    /// direction: a container with thousands of slots contributes no edge and
    /// everything it points at stays rooted.
    fn edges(&self, out: &mut Vec<NodeId>, values: &mut Vec<Value>, limit: usize) {
        match self {
            Slot::Object(rc) => {
                let Ok(o) = rc.try_borrow() else { return };
                for v in o.props.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                for v in o.getters.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                for v in &o.elements {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                if let Some(v) = &o.proto {
                    push_value(v, out, limit);
                }
                if let Some(v) = &o.boxed {
                    push_value(v, out, limit);
                }
                if let Some((target, handler)) = &o.proxy {
                    push_value(target, out, limit);
                    push_value(handler, out, limit);
                }
                // `assign_hook` is a host closure; what it captures is opaque to
                // the collector and stays an external reference.
            }
            Slot::Function(rc) => {
                if let Function::User { closure, .. } = &**rc {
                    out.push(NodeId::of_env(closure));
                }
                // Statics, accessors and the prototype object live in the
                // address-keyed table in `proto.rs`; they are owned by the
                // function and die with it (`Drop for Function` removes the
                // entry), so they are edges of this node. They are pushed into
                // the pass's reusable buffer: a `Vec` per function was 1 695 of
                // the 1 731 allocation calls a pass made. The clones stay there
                // until the next function clears it or the pass ends; every
                // candidate is held alive by the pass anyway, so nothing can be
                // freed early.
                values.clear();
                super::proto::push_fn_entry_values(rc, values);
                for v in values.iter() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
            }
            Slot::Scope(rc) => {
                let Ok(s) = rc.try_borrow() else { return };
                for v in s.vars.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                if let Some(args) = &s.args {
                    for v in args {
                        if out.len() >= limit {
                            return;
                        }
                        push_value(v, out, limit);
                    }
                }
                if let Some(parent) = &s.parent {
                    out.push(NodeId::of_env(parent));
                }
            }
            Slot::Promise(rc) => {
                let Ok(p) = rc.try_borrow() else { return };
                push_value(&p.value, out, limit);
                for (on_ok, on_err, chained) in &p.reactions {
                    push_value(on_ok, out, limit);
                    push_value(on_err, out, limit);
                    if let Some(v) = chained {
                        push_value(v, out, limit);
                    }
                }
                for v in p.props.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
            }
        }
    }
}

/// Clear a dead object's slots. The taken maps drop outside the borrow, so the
/// containers they reach can be freed without re-entering this object.
fn sweep_object(rc: &Rc<RefCell<Object>>) {
    let Ok(mut o) = rc.try_borrow_mut() else { return };
    let props = std::mem::take(&mut o.props);
    let getters = std::mem::take(&mut o.getters);
    let elements = std::mem::take(&mut o.elements);
    o.order.clear();
    o.proto = None;
    o.boxed = None;
    o.proxy = None;
    o.assign_hook = None;
    drop(o);
    drop(props);
    drop(getters);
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

/// Slots of one container the pass reads. Past it the container contributes no
/// edge (everything it points at stays rooted) so a single huge array cannot
/// make one pass unbounded.
const MAX_EDGES_PER_NODE: usize = 16_384;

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

thread_local! {
    /// The sweep's ceiling for this thread. `usize::MAX` means "not read yet".
    static SWEEP_CAP: Cell<usize> = const { Cell::new(usize::MAX) };
}

fn sweep_cap() -> usize {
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
fn threshold() -> usize {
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

fn stress_enabled() -> bool {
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

fn report_enabled() -> bool {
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
mod cpuclock {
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

fn pass_log_nanos() -> Option<u64> {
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
fn slice_budget() -> usize {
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

/// Handles the registry holds, dead ones included: live containers plus the shells
/// whose handle has not been pruned yet. [`stats`] prunes before counting and only
/// reports live containers; this is what tells whether the prune is keeping up.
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
    /// registry does not control. Only filled under `SF_GC_STATS=1`: splitting
    /// the two means deferring the release to the end of the tick, and the box is
    /// touched twice, so the default path releases each handle where it finds it.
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
/// `Weak` keeps the allocation reserved after the value inside it was dropped),
/// but a full `retain` is a walk of the whole heap. This visits a bounded window
/// instead and wraps around, so the work per call is bounded and the whole
/// registry is still covered over the following calls. Removal is a `swap_remove`:
/// registry order is a locality heuristic for the pass window, never a semantic.
fn prune_window<T>(
    v: &mut Vec<Weak<T>>,
    cursor: &mut usize,
    budget: usize,
    mut dead: Option<&mut Vec<Weak<T>>>,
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
        if v[i].strong_count() == 0 {
            let gone = v.swap_remove(i);
            match dead.as_deref_mut() {
                // Measurement mode: hold it so the release can be timed on its
                // own (`Registry::flush_spares`).
                Some(d) => d.push(gone),
                None => drop(gone),
            }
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
fn prune_tail<T>(
    v: &mut Vec<Weak<T>>,
    budget: usize,
    mut dead: Option<&mut Vec<Weak<T>>>,
) -> usize {
    let mut visited = 0usize;
    let mut i = v.len();
    while visited < budget && i > 0 {
        i -= 1;
        visited += 1;
        if v[i].strong_count() == 0 {
            let gone = v.swap_remove(i);
            match dead.as_deref_mut() {
                Some(d) => d.push(gone),
                None => drop(gone),
            }
        }
    }
    visited
}

impl Registry {
    /// Drop every dead handle. `gc_stats()` and `collect()` use this — an explicit
    /// host call may walk the heap; a pass uses [`Registry::prune_some`] instead.
    fn prune(&mut self) {
        self.objects.retain(|w| w.strong_count() > 0);
        self.functions.retain(|w| w.strong_count() > 0);
        self.scopes.retain(|w| w.strong_count() > 0);
        self.promises.retain(|w| w.strong_count() > 0);
    }

    /// Drop dead handles from one bounded window of the registry, returning
    /// `(positions visited, handles removed)`.
    fn prune_some(&mut self, budget: usize, trace: bool) -> (usize, usize) {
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
            if trace { Some(&mut self.spare_objects) } else { None },
        );
        let (v1, r1) = prune_window(
            &mut self.functions,
            &mut self.prune_cursor[1],
            share(lens[1]),
            if trace { Some(&mut self.spare_functions) } else { None },
        );
        let (v2, r2) = prune_window(
            &mut self.scopes,
            &mut self.prune_cursor[2],
            share(lens[2]),
            if trace { Some(&mut self.spare_scopes) } else { None },
        );
        let (v3, r3) = prune_window(
            &mut self.promises,
            &mut self.prune_cursor[3],
            share(lens[3]),
            if trace { Some(&mut self.spare_promises) } else { None },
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
    /// allocation: [`MAX_SWEEP_PER_TICK`] positions is about a tenth of a
    /// millisecond, which bounds both the tick and the tail of a mass drop.
    fn tick_budget(&self) -> usize {
        (self.backlog() / BACKLOG_DIVISOR).clamp(SWEEP_PER_TICK, sweep_cap())
    }

    /// The periodic prune of the allocation path: the entries added since the last
    /// tick, then a rotating sweep sized by the backlog.
    ///
    /// Timed because it runs inside an allocation: the numbers are what says
    /// whether the window is small enough to live under the p99 budget.
    fn prune_recent(&mut self) {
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
            if trace { Some(&mut self.spare_objects) } else { None },
        ) + prune_tail(
            &mut self.functions,
            recent[1],
            if trace { Some(&mut self.spare_functions) } else { None },
        ) + prune_tail(
            &mut self.scopes,
            recent[2],
            if trace { Some(&mut self.spare_scopes) } else { None },
        ) + prune_tail(
            &mut self.promises,
            recent[3],
            if trace { Some(&mut self.spare_promises) } else { None },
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
    fn snapshot(&self) -> GcStats {
        GcStats {
            objects: self.objects.len(),
            functions: self.functions.len(),
            scopes: self.scopes.len(),
            promises: self.promises.len(),
            allocations: self.allocated,
            allocations_since_collect: SINCE.with(|s| s.get()),
            collections: self.collections,
            reclaimed: self.reclaimed,
            live_bytes: self.objects.len() * std::mem::size_of::<Object>()
                + self.functions.len() * std::mem::size_of::<Function>()
                + self.scopes.len() * std::mem::size_of::<Scope>()
                + self.promises.len() * std::mem::size_of::<Promise>(),
            examined: self.examined,
            pass_nanos_last: self.pass_nanos_last,
            pass_nanos_max: self.pass_nanos_max,
        }
    }
}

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

fn collect_inner(budget: Option<usize>) -> GcStats {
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
    #[cfg(feature = "count-alloc")]
    let mut alloc_marks = [0u64; 6];
    #[cfg(target_os = "macos")]
    let cpu_start = if slow_log.is_some() { cpuclock::now() } else { 0 };
    let mut last = started;
    macro_rules! lap {
        ($i:expr) => {
            if slow_log.is_some() {
                let now = std::time::Instant::now();
                phase_ms[$i] = (now - last).as_secs_f64() * 1e3;
                last = now;
                #[cfg(feature = "count-alloc")]
                {
                    alloc_marks[$i] = crate::alloc_count::calls();
                }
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
            let allocs = crate::alloc_count::calls().saturating_sub(allocs_start);
            #[cfg(feature = "count-alloc")]
            let alloc_split = [
                alloc_marks[0].saturating_sub(allocs_start),
                alloc_marks[1].saturating_sub(alloc_marks[0]),
                alloc_marks[2].saturating_sub(alloc_marks[1]),
                alloc_marks[3].saturating_sub(alloc_marks[2]),
                alloc_marks[4].saturating_sub(alloc_marks[3]),
                alloc_marks[5].saturating_sub(alloc_marks[4]),
            ];
            #[cfg(feature = "count-alloc")]
            let counted = format!(" allocs={allocs} split={alloc_split:?}");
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
