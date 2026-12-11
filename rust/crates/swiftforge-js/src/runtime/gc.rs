//! Allocation accounting and cycle collection over the reference-counted heap
//! (ADR 0042, ADR 0074).
//!
//! The collector itself lives in `swiftforge-js-gc`: the registry, the
//! trial-deletion pass, the prune and the knobs. It reads a container only
//! through `GcNode`, so it names no `Value` and no `Env`. This module supplies
//! the interpreter's half — the edges of an `Object`, a `Scope`, a `Promise` and
//! a `Function`, in [`nodes`] — plus what is genuinely the interpreter's: the
//! allocation funnel, the root set and the safepoint probe.
//!
//! ## Why this exists
//!
//! Every JavaScript container is `Rc`-shared, and reference counting frees a
//! graph only when no edge survives. A container that reaches itself is never
//! freed. The common case is a declaration bound in the scope it closes over:
//! `function make(){ function C(){} }` builds `frame -> C -> closure -> frame`,
//! and the pair outlives the call. The collector reclaims those cycles by trial
//! deletion (Bacon–Rajan 2001): the registry is the candidate set, each
//! candidate's outgoing edges are enumerated, the internal edges are subtracted
//! from `Rc::strong_count`, and what remains is the external count.
//!
//! It is not a tracing collector and there is no heap: the values keep living in
//! `Rc` boxes, and a cycle is only broken at a safepoint ([`collection_due`],
//! called between statements, at call return and at the end of a run).
//!
//! ## Roots: the prerequisite of ADR 0042 step 3
//!
//! A tracing collector cannot start from `Rc` counts: it needs to know which
//! containers the *program* still holds. [`RootSet`] is that list. It holds
//! strong references on purpose — a pass runs between two points of the
//! interpreter, and every value the interpreter still needs must be alive while
//! the pass reads its edges.
//!
//! **The interpreter fills it at every safepoint** (`Interpreter::push_roots`):
//! `global`, `this`, `module_exports`, `pending_throw`, `new_target`, the
//! built-in `eval`, the inline cache's value, the module cache's exports and the
//! values of exceptions crossing `Err(Error)`. What stays invisible: operand
//! temporaries and call frames (Rust locals in `eval.rs`), the microtask queue
//! and native closure captures.
//!
//! ## Known limits (documented in `docs/standards/gc.md`)
//!
//! * A container that dies is only *dropped* when every edge into it can be
//!   cleared. `Rc<Function>` is immutable, so a function's `closure` edge is
//!   never cleared; it goes when the scope that binds it is cleared.
//! * Nothing reachable only from a value the collector cannot see into (a native
//!   closure's captures, a generator state, the module cache) is collected.
//! * The collector is bounded but not incremental: a pass examines at most
//!   `SF_GC_SLICE` candidates, so its pause follows that window and not the size
//!   of the heap. A garbage cluster wider than one window is only reclaimed by
//!   [`collect`], which walks everything.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::value::{Function, Object, Promise, Value};

use super::{Env, Scope};

mod nodes;

pub(crate) use swiftforge_js_gc::collection_due;
pub use swiftforge_js_gc::{
    allocated, collect, collect_slice, prune_stats, reset_prune_stats, set_slice, set_stress,
    set_threshold, stats, tick_ceiling, tracked, GcStats, PruneStats,
};

/// Hand the collector the allocation counter the `count-alloc` probe owns, so a
/// slow-pass log can report what one pass allocated.
#[cfg(feature = "count-alloc")]
pub(crate) fn install_alloc_probe() {
    swiftforge_js_gc::set_alloc_counter(crate::alloc_count::calls);
}

/// Allocate an object and register it as a collection candidate.
pub(crate) fn object(o: Object) -> Rc<RefCell<Object>> {
    swiftforge_js_gc::object(o)
}

/// Allocate a function and register it as a collection candidate. Native
/// functions are leaves; registering them costs one `Weak` and makes the live
/// count complete.
pub fn function(f: Function) -> Rc<Function> {
    swiftforge_js_gc::function(f)
}

/// Allocate a scope and register it as a collection candidate.
pub(crate) fn scope(s: Scope) -> Env {
    swiftforge_js_gc::scope(s)
}

/// Allocate a promise and register it as a collection candidate.
pub(crate) fn promise(p: Promise) -> Rc<RefCell<Promise>> {
    swiftforge_js_gc::promise(p)
}

/// The roots a tracing collector must start from.
///
/// Push what the interpreter still needs before a safepoint and clear it after:
/// every container the set holds is a root, and a cycle that only the set holds
/// survives a pass (see `a_cycle_rooted_by_the_set_survives_until_the_set_clears_it`).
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
fn enumerate_roots(set: &RootSet, out: &mut Vec<swiftforge_js_gc::NodeId>) {
    for env in &set.scopes {
        out.push(nodes::id_of_env(env));
    }
    for value in &set.values {
        if let Some(id) = nodes::id_of_value(value) {
            out.push(id);
        }
    }
}

thread_local! {
    /// `SF_GC_ROOTS=1` prints the root count at every safepoint; 0 is unread.
    static ROOTS_PROBE: Cell<u8> = const { Cell::new(0) };
}

/// Whether a safepoint should print the roots it pushed. Off by default: the
/// probe exists to show that the root set is filled, and printing on every
/// safepoint would drown a real run.
fn roots_probe() -> bool {
    match ROOTS_PROBE.with(|c| c.get()) {
        0 => {
            let on = std::env::var("SF_GC_ROOTS")
                .map(|v| v == "1")
                .unwrap_or(false);
            ROOTS_PROBE.with(|c| c.set(if on { 2 } else { 1 }));
            on
        }
        n => n == 2,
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
        assert!(
            interp.roots.values().len() >= 1,
            "no built-in value is rooted"
        );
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
