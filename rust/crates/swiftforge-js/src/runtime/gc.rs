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
//! * The collector is not incremental: a pass walks every live container and its
//!   slots. That is affordable at the current allocation rate and is what
//!   step 4 (`docs/standards/gc.md`) has to fix.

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

fn push_value(v: &Value, out: &mut Vec<NodeId>) {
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

    /// Every container this one holds a strong reference to.
    ///
    /// A borrow that fails (a container mutably borrowed right now) contributes
    /// no edges, which understates internal references and therefore keeps the
    /// target alive: the safe direction.
    fn edges(&self, out: &mut Vec<NodeId>) {
        match self {
            Slot::Object(rc) => {
                let Ok(o) = rc.try_borrow() else { return };
                for v in o.props.values() {
                    push_value(v, out);
                }
                for v in o.getters.values() {
                    push_value(v, out);
                }
                for v in &o.elements {
                    push_value(v, out);
                }
                if let Some(v) = &o.proto {
                    push_value(v, out);
                }
                if let Some(v) = &o.boxed {
                    push_value(v, out);
                }
                if let Some((target, handler)) = &o.proxy {
                    push_value(target, out);
                    push_value(handler, out);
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
                // entry), so they are edges of this node.
                for v in super::proto::fn_entry_values(rc) {
                    push_value(&v, out);
                }
            }
            Slot::Scope(rc) => {
                let Ok(s) = rc.try_borrow() else { return };
                for v in s.vars.values() {
                    push_value(v, out);
                }
                if let Some(args) = &s.args {
                    for v in args {
                        push_value(v, out);
                    }
                }
                if let Some(parent) = &s.parent {
                    out.push(NodeId::of_env(parent));
                }
            }
            Slot::Promise(rc) => {
                let Ok(p) = rc.try_borrow() else { return };
                push_value(&p.value, out);
                for (on_ok, on_err, chained) in &p.reactions {
                    push_value(on_ok, out);
                    push_value(on_err, out);
                    if let Some(v) = chained {
                        push_value(v, out);
                    }
                }
                for v in p.props.values() {
                    push_value(v, out);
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
             since_collect={} collections={} reclaimed={}",
            self.objects,
            self.functions,
            self.scopes,
            self.promises,
            self.live_bytes,
            self.allocations,
            self.allocations_since_collect,
            self.collections,
            self.reclaimed,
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
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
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

/// Dead handles are pruned this often (in allocations), independently of a
/// collection: a `Weak` keeps its container's memory reserved until it is
/// dropped, and a container shell is a few hundred bytes, so leaving 50 000 dead
/// handles behind is megabytes of RSS for nothing. Pruning is one linear read of
/// `Weak::strong_count`, so it is amortised over these allocations.
const PRUNE_EVERY: u64 = 4_096;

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

/// Pin the allocation threshold for this thread (tests, probes).
pub fn set_threshold(n: usize) {
    assert!(n > 0, "a collection threshold must be at least one allocation");
    THRESHOLD.with(|t| t.set(n));
    FIXED.with(|f| f.set(2));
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
                reg.prune();
            }
        }
    });
}

/// Allocate an object and register it as a collection candidate.
pub(crate) fn object(o: Object) -> Rc<RefCell<Object>> {
    let rc = Rc::new(RefCell::new(o));
    register(|reg| reg.objects.push(Rc::downgrade(&rc)));
    rc
}

/// Allocate a function and register it as a collection candidate. Native
/// functions are leaves; registering them costs one `Weak` and makes the live
/// count complete.
pub(crate) fn function(f: Function) -> Rc<Function> {
    let rc = Rc::new(f);
    register(|reg| reg.functions.push(Rc::downgrade(&rc)));
    rc
}

/// Allocate a scope and register it as a collection candidate.
pub(crate) fn scope(s: Scope) -> Env {
    let rc = Rc::new(RefCell::new(s));
    register(|reg| reg.scopes.push(Rc::downgrade(&rc)));
    rc
}

/// Allocate a promise and register it as a collection candidate.
pub(crate) fn promise(p: Promise) -> Rc<RefCell<Promise>> {
    let rc = Rc::new(RefCell::new(p));
    register(|reg| reg.promises.push(Rc::downgrade(&rc)));
    rc
}

impl Registry {
    /// Drop the handles whose container is already gone. This is the only way a
    /// container's memory comes back: a live `Weak` keeps the allocation
    /// reserved even after the value inside it has been dropped.
    fn prune(&mut self) {
        self.objects.retain(|w| w.strong_count() > 0);
        self.functions.retain(|w| w.strong_count() > 0);
        self.scopes.retain(|w| w.strong_count() > 0);
        self.promises.retain(|w| w.strong_count() > 0);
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
        }
    })
}

/// Run one collection pass, returning the accounting afterwards.
///
/// Safe to call anywhere: every container the caller still holds a value of is an
/// external reference and is therefore kept.
pub fn collect() -> GcStats {
    if COLLECTING.replace(true) {
        // A collection is already running (it cannot start from here in
        // practice, but a drop hook could ask). Do not re-enter.
        return stats();
    }

    // 1. Candidates: every registered container that is still strong, with the
    //    count read *before* this pass takes a reference of its own.
    let mut candidates: Vec<(NodeId, usize, Slot)> = Vec::new();
    REGISTRY.with(|cell| {
        let mut reg = cell.borrow_mut();
        reg.prune();
        reg.collections += 1;
        SINCE.with(|s| s.set(0));

        for w in &reg.objects {
            let strong = w.strong_count();
            if let Some(rc) = w.upgrade() {
                let id = NodeId {
                    kind: Kind::Object,
                    ptr: Rc::as_ptr(&rc) as usize,
                };
                candidates.push((id, strong, Slot::Object(rc)));
            }
        }
        for w in &reg.functions {
            let strong = w.strong_count();
            if let Some(rc) = w.upgrade() {
                let id = NodeId {
                    kind: Kind::Function,
                    ptr: Rc::as_ptr(&rc) as usize,
                };
                candidates.push((id, strong, Slot::Function(rc)));
            }
        }
        for w in &reg.scopes {
            let strong = w.strong_count();
            if let Some(rc) = w.upgrade() {
                let id = NodeId::of_env(&rc);
                candidates.push((id, strong, Slot::Scope(rc)));
            }
        }
        for w in &reg.promises {
            let strong = w.strong_count();
            if let Some(rc) = w.upgrade() {
                let id = NodeId {
                    kind: Kind::Promise,
                    ptr: Rc::as_ptr(&rc) as usize,
                };
                candidates.push((id, strong, Slot::Promise(rc)));
            }
        }
    });

    if candidates.is_empty() {
        COLLECTING.set(false);
        return stats();
    }

    // 2. Trial deletion: enumerate edges, then subtract the internal ones.
    //    One identity lookup per edge target, then dense vectors: a pass is
    //    linear in the live set, so it is kept free of per-node hashing.
    let mut index: HashMap<NodeId, u32> = HashMap::with_capacity(candidates.len());
    for (i, (id, _, _)) in candidates.iter().enumerate() {
        index.insert(*id, i as u32);
    }
    let mut edges: Vec<Vec<u32>> = Vec::with_capacity(candidates.len());
    let mut incoming: Vec<u32> = vec![0; candidates.len()];
    for (_, _, slot) in &candidates {
        let mut out = Vec::new();
        slot.edges(&mut out);
        let mut kept: Vec<u32> = Vec::with_capacity(out.len());
        for target in &out {
            if let Some(i) = index.get(target) {
                incoming[*i as usize] += 1;
                kept.push(*i);
            }
        }
        edges.push(kept);
    }
    drop(index);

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
        for target in &edges[i as usize] {
            if !marked[*target as usize] {
                marked[*target as usize] = true;
                stack.push(*target);
            }
        }
    }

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

    // Drop the pass's own references last, so a freed cluster does not pull a
    // container out from under the sweep.
    drop(candidates);
    drop(edges);
    drop(marked);
    drop(stack);

    REGISTRY.with(|cell| {
        if let Ok(mut reg) = cell.try_borrow_mut() {
            reg.reclaimed += reclaimed;
        }
    });
    COLLECTING.set(false);

    let after = stats();
    if FIXED.with(|f| f.get()) != 2 {
        let next = after.containers().clamp(MIN_THRESHOLD, MAX_THRESHOLD);
        THRESHOLD.with(|t| t.set(next));
    }
    if report_enabled() {
        eprintln!("SF_GC_STATS collect: {after} (reclaimed {reclaimed})");
    }
    after
}
