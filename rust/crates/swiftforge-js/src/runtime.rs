//! Tree-walking interpreter: environments, evaluation, function calls, and a
//! host context for DOM bindings.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::error::{Error, Result};
use crate::value::{
    apply_binary, apply_unary, has_in, symbol_key_id, to_property_key, Function, Object, Promise,
    PromiseState, Value, Wrapper, SYMBOL_KEY_PREFIX,
};

mod promise; mod modules; mod exec; mod eval; mod member; mod calls; mod proxy; mod generator; mod dispatch;
pub mod native;
/// The `BigInt` operator rules and its global (ADR 0067).
pub(crate) mod bigint;
pub(crate) mod timezone;

/// Allocation accounting and the reference-count cycle collector. See
/// `docs/decisions/0042-garbage-collection.md` and `docs/standards/gc.md`.
pub mod gc;

/// The bytecode tier: a compiler and a stack VM for the pure computational
/// subset, with the tree walker kept as the oracle (ADR 0042 step 2).
pub mod bytecode;

pub mod builtins;

/// A lexical environment: a scope with a parent.
pub type Env = Rc<RefCell<Scope>>;

/// A single scope.
pub struct Scope {
    vars: crate::value::PropMap,
    parent: Option<Env>,
    /// The call's argument list, materialised into an `arguments` array only
    /// if the function (or a nested arrow) actually reads it. Building that
    /// array for every call cost an allocation per call for no benefit.
    args: Option<Vec<Value>>,
    /// Whether a `var` declared here belongs to this scope: a function frame, a
    /// module body or the global scope. Blocks, catch clauses and switch bodies
    /// are not, so their `var`s belong to an enclosing frame (which is where
    /// `eval` must hoist them).
    var_scope: bool,
}

impl Scope {
    pub fn new(parent: Option<Env>) -> Env {
        // The root scope is the global frame; anything created inside one is a
        // block until it says otherwise (see `frame`).
        let var_scope = parent.is_none();
        gc::scope(Scope {
            vars: crate::value::PropMap::default(),
            parent,
            args: None,
            var_scope,
        })
    }

    /// A scope that owns its `var` bindings: a function frame or a module body.
    pub fn frame(parent: Option<Env>) -> Env {
        let env = Scope::new(parent);
        env.borrow_mut().var_scope = true;
        env
    }

    /// A scope pre-sized for `n` bindings (function parameters and locals), so
    /// the map does not have to grow while the call is being set up.
    pub fn with_capacity(n: usize, parent: Option<Env>) -> Env {
        gc::scope(Scope {
            vars: crate::value::PropMap::with_capacity_and_hasher(
                n,
                std::hash::BuildHasherDefault::default(),
            ),
            parent,
            args: None,
            var_scope: true,
        })
    }

    /// Record this frame's argument list; the `arguments` array is built from
    /// it only if the program reads that binding.
    pub fn set_arguments(&mut self, args: Vec<Value>) {
        self.args = Some(args);
    }

    pub fn define(&mut self, name: String, v: Value) {
        self.vars.insert(name, v);
    }

    /// Whether `name` is bound in *this* scope (not an ancestor).
    pub fn has_own(&self, name: &str) -> bool {
        self.vars.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        if name == "arguments" {
            if let Some(args) = &self.args {
                return Some(Value::array(args.clone()));
            }
        }
        match &self.parent {
            Some(p) => p.borrow().get(name),
            None => None,
        }
    }

    pub fn assign(&mut self, name: &str, v: Value) -> bool {
        if let Some(slot) = self.vars.get_mut(name) {
            *slot = v;
            return true;
        }
        // `arguments = ...` binds to this frame's implicit binding.
        if name == "arguments" {
            if let Some(args) = &self.args {
                self.vars.insert(name.to_string(), Value::array(args.clone()));
                self.vars.insert(name.to_string(), v);
                return true;
            }
        }
        match &self.parent {
            Some(p) => p.borrow_mut().assign(name, v),
            None => false,
        }
    }
}

/// The nearest scope a `var` belongs to: the enclosing function frame, module
/// or the global scope. Blocks, catch clauses and switch bodies are transparent.
pub(crate) fn enclosing_var_scope(env: &Env) -> Env {
    let mut cur = env.clone();
    loop {
        let parent = {
            let scope = cur.borrow();
            if scope.var_scope {
                return cur.clone();
            }
            scope.parent.clone()
        };
        match parent {
            Some(p) => cur = p,
            None => return cur.clone(),
        }
    }
}

/// A host context: callbacks the embedder (DOM layer) provides.
/// True when a function body opens with a `"use strict"` directive. Such a
/// function keeps `this` undefined on a call with no receiver; a sloppy one
/// gets the global object, as every browser does.
pub(crate) fn body_is_strict(body: &[crate::ast::Stmt]) -> bool {
    for s in body {
        match s {
            crate::ast::Stmt::Expr(crate::ast::Expr::String(d)) if d == "use strict" => return true,
            crate::ast::Stmt::Expr(crate::ast::Expr::String(_)) => continue,
            _ => return false,
        }
    }
    false
}

pub trait Context {
    /// Get a global by name (e.g. "document", "window", "console").
    fn get_global(&self, name: &str) -> Option<Value>;
    /// The global scope behind a window object, when that window is another
    /// realm's (a frame's). `None` means the interpreter's own global scope.
    fn global_scope_for(&self, _window: &Value) -> Option<Env> {
        None
    }
    /// Get a property on a host object (DOM nodes, etc.).
    fn get_prop(&self, object: &Value, key: &str) -> Option<Value>;
    /// True when a host object has this property, even if `get_prop` cannot
    /// produce a value for it: an HTML event handler IDL attribute exists
    /// whether or not a handler is set, so `"oninput" in document` holds.
    fn has_prop(&self, object: &Value, key: &str) -> bool {
        let _ = (object, key);
        false
    }
    /// Set a property on a host object.
    fn set_prop(&self, object: &Value, key: &str, value: Value) -> bool;
    /// Call a method on a host object.
    fn call_method(&self, this: &Value, method: &str, args: Vec<Value>) -> Option<Result<Value>>;
    /// Identity of the document this context serves, unique for the life of the
    /// thread. Mutation observers are registered per thread, and node ids
    /// collide between documents (a page and its replaced frame both start at
    /// 0), so delivery compares this number before it compares a node. `0` is
    /// the answer for a context that holds no document of its own, which is
    /// what the test contexts in this crate want.
    fn page_identity(&self) -> usize {
        0
    }
    /// Resolve a module specifier to its source text (ES modules).
    fn get_module_source(&self, spec: &str) -> Option<String> {
        let _ = spec;
        None
    }
    /// Map a module's generated byte offset to the original (pre-minification)
    /// identifier name, via its source map.
    fn get_original_name(&self, module_url: &str, offset: usize) -> Option<String> {
        let _ = (module_url, offset);
        None
    }
    /// Pump the host event loop one step, returning a callback for the
    /// interpreter to invoke (timer/rAF), or None if nothing is pending.
    fn pump_event_loop(&self) -> Option<Value> {
        None
    }
    /// Report an error no script can catch: one thrown out of a microtask, a
    /// timer callback or a listener. A host records it (browser console) so the
    /// page's own failure to start is visible instead of silent.
    fn report_error(&self, message: &str) {
        let _ = message;
    }
    /// Settle host work that a microtask can create: a DOM render inserts
    /// custom elements whose constructor and `connectedCallback` must still
    /// run, exactly as a browser upgrades them when they are inserted.
    fn settle_host(&self, _it: &mut Interpreter) {}

    /// Settle host-level asynchronous work that does not need a timer: a
    /// `fetch` answered on a worker, which the blocking `await` below has no
    /// event loop for. The web layer settles its pending promises here.
    fn poll_async(&self, _it: &mut Interpreter) {}

    /// Whether a host-level request is still in flight, so the blocking
    /// `await` waits for it instead of giving up as it does when no timer
    /// is due.
    fn has_async_work(&self) -> bool {
        false
    }

    /// Block until host-level work may have an answer, or `timeout` passes.
    ///
    /// The blocking `await` loop sleeps here when a request is in flight: a
    /// host that can wake it on an answer does so, and the timeout only bounds
    /// a wait for a worker that died without signalling.
    fn wait_async(&self, _timeout: std::time::Duration) {}
    /// Host factory used by `new` on a registered custom element class.
    fn create_element(&self, _tag: &str) -> Option<Value> { None }
    /// The propagation path of a host node: the node first, then each ancestor
    /// in its own tree, ending at that tree's root (a document or a shadow
    /// root). The default is a node with no ancestors.
    fn event_path(&self, node: &Value) -> Vec<Value> {
        vec![node.clone()]
    }
    /// The listeners registered on one host node for one event type, in
    /// registration order, with the options each was registered with.
    fn node_listeners(&self, node: &Value, event_type: &str) -> Vec<ListenerSpec> {
        let _ = (node, event_type);
        Vec::new()
    }
    /// Drop one listener by identity: what a `once` listener needs before it
    /// runs, so it cannot be reached by a later dispatch even if it throws.
    fn remove_listener(&self, id: u64) {
        let _ = id;
    }
    /// Build a host-raised event object, with the methods a listener expects
    /// (`preventDefault`, `stopPropagation`, `composedPath`). The default is
    /// none, and the dispatcher then works with the bare object it was given.
    fn make_event(&self, type_: &str, bubbles: bool, cancelable: bool) -> Option<Value> {
        let _ = (type_, bubbles, cancelable);
        None
    }
}

/// One registered DOM listener, as the dispatch algorithm needs it: the host
/// owns the registry, the interpreter runs the phases.
#[derive(Clone)]
pub struct ListenerSpec {
    /// Identity of this registration, used to consume a `once` listener.
    pub id: u64,
    pub callback: Value,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
}

/// A completion signal from executing a statement.
enum Completion {
    Normal,
    Return(Value),
    Throw(Value),
    /// `break`, optionally carrying a label (`Some(label)` for `break label`).
    Break(Option<String>),
    /// `continue`, optionally carrying a label.
    Continue(Option<String>),
}

pub(crate) mod stack;

/// A microtask: a thunk to run after the current script, before rendering.
pub type Microtask = Box<dyn FnOnce(&mut dyn native::NativeHost) -> Result<()>>;

/// The interpreter.
pub struct Interpreter<'a> {
    pub ctx: &'a dyn Context,
    global: Env,
    /// Current `this` binding.
    this: Option<Value>,
    /// Call depth guard against unbounded recursion.
    depth: usize,
    /// Lowest native stack address a call may occupy (see [`stack`]).
    stack_floor: usize,
    /// Microtask queue (promises). Drained between tasks.
    microtasks: std::collections::VecDeque<Microtask>,
    /// Current module's export object, when evaluating a module.
    module_exports: Option<Value>,
    /// Evaluated modules for this interpreter: url -> exports object.
    ///
    /// Per interpreter, not per thread: two documents on one thread (a
    /// throwaway probe page and the page under test, or two tabs of an
    /// embedder) must not share a namespace, or the second document reuses
    /// the first document's module scopes and with them its `global`
    /// bindings — timers and `requestAnimationFrame` included.
    module_cache: std::cell::RefCell<std::collections::HashMap<String, Value>>,
    /// M9 profiling counters.
    profile: Profile,
    /// M9 monomorphic inline cache: last (object, key) -> value.
    /// `(object uid, key, object version, value)` — the uid, not the address,
    /// because the allocator recycles addresses and the cache would then serve
    /// a dead object's property; the version catches writes that bypass
    /// `set_member` (host code calling `Object::set`).
    ic: Option<(u64, String, u64, Value)>,
    /// Current module URL for relative import resolution.
    current_module: Option<String>,
    /// Most recent module URL evaluated. Used as a fallback base for relative
    /// dynamic-import specifiers when `current_module` has been restored to
    /// `None` (e.g. a lazy route chunk imported during React's deferred render,
    /// which runs after the entry module finished evaluating).
    last_module: Option<String>,
    /// Label of the loop currently being entered via a labeled statement, so
    /// `break label` / `continue label` bind to the correct loop.
    bound_label: Option<String>,
    /// Label of the loop whose body is currently executing (set for the body
    /// duration). The `for`-desugar's `NoScopeBlock` uses it to decide whether
    /// a propagating `continue label` should still run the loop update.
    current_loop_label: Option<String>,
    /// Line of the most recent call expression (for error reporting).
    last_call_line: u32,
    /// Byte offset of the most recent call's callee (for error reporting).
    last_call_offset: usize,
    /// Simple JS call stack for error reporting. Names and module URLs are
    /// shared (`Rc<str>`), so pushing a frame is two refcount bumps instead of
    /// three string allocations — this runs on every call.
    call_stack: Vec<(Option<Rc<str>>, Option<Rc<str>>)>,
    /// `current_module` as a shared string, for cheap call frames.
    current_module_rc: Option<Rc<str>>,
    /// Remaining interpreter steps (synchronous-loop watchdog).
    step_budget: u64,
    /// Set while an async function body runs as a coroutine: `await` suspends
    /// there instead of blocking the interpreter.
    pub(crate) await_suspends: bool,
    /// Set while the host settles deferred work after a microtask drain.
    pub(crate) settling_host: bool,
    /// Set while the async driver pumps the host loop after a suspension, so a
    /// nested async call inside a pumped callback does not pump again.
    pub(crate) pumping_async: bool,
    /// Whether an `async` body pumps the host loop while it waits for a promise.
    ///
    /// A load's scripts need that to settle inside the call, but a job the user
    /// started (a benchmark run, a network chain) must hand control back so the
    /// host can draw the frames it advances in. The host clears it around a
    /// frame tick and an input dispatch.
    pub pump_host_on_await: bool,
    /// A real-time limit for `drain_microtasks`. The host sets it around a frame
    /// tick and an input dispatch so that a long chain of `await`s hands the
    /// frame back instead of running to its end inside one call.
    pub microtask_deadline: Option<std::time::Instant>,
    /// A rejected promise awaiting resurfaces here so `try/catch` can see it.
    pending_throw: Option<Value>,
    /// The global `eval` function. A call spelled `eval(...)` compares the
    /// callee against it: the built-in runs in the caller's scope, any other
    /// value bound to the name stays an ordinary function.
    builtin_eval: Option<Value>,
    /// The constructor of the `new` call being run: `new.target` inside its
    /// body (and the closures it creates) answers this, `undefined` in a plain
    /// call. `call_with_this` moves it into the constructor's own frame.
    pub(crate) new_target: Option<Value>,
    /// Set while a native constructor runs under `new`. A native that is not a
    /// constructor (`BigInt`) reads it to refuse the call, and no user code
    /// sees it: `new.target` has its own field above.
    pub(crate) native_construct: bool,
    /// Original JS value for a thrown exception crossing Rust `Err(Error)`
    /// boundaries, keyed by its formatted error message so `try/catch` and
    /// promises preserve object identity (`t === SuspenseException`).
    /// Original JS values for exceptions crossing Rust `Err(Error)` boundaries,
    /// keyed by formatted message. A *stack*, not a single slot: a throw raised
    /// while an earlier one is still unwinding (a `finally`, a getter, or a
    /// Suspense exception re-thrown through a catch) would otherwise clobber the
    /// earlier value and lose object identity — which React relies on.
    thrown_values: Vec<(String, Value)>,
    /// What the interpreter still holds, for the collector (ADR 0042 step 3).
    /// Strong on purpose: a pass reads these edges, so they outlive it.
    roots: gc::RootSet,
}

/// Lightweight interpreter telemetry (M9). Cheap counters, no allocation.
#[derive(Default, Clone)]
pub struct Profile {
    /// Programs `run` executed on the bytecode VM rather than the tree walker.
    /// The tier is all-or-nothing per program, so this counts whole scripts.
    pub vm_runs: u64,
    /// Call frames the VM pushed, so a test can tell a compiled call from one
    /// that entered the tree walker.
    pub vm_frames: u64,
    pub evals: u64,
    pub calls: u64,
    pub member_gets: u64,
    pub member_sets: u64,
    /// Property-access inline-cache hits (monomorphic fast path).
    pub ic_hits: u64,
    /// Property-access inline-cache misses.
    pub ic_misses: u64,
}

impl Profile {
    pub fn report(&self) -> String {
        format!(
            "evals={} calls={} gets={} sets={} ic_hits={} ic_misses={}",
            self.evals, self.calls, self.member_gets, self.member_sets, self.ic_hits, self.ic_misses
        )
    }
}

thread_local! {
    /// Accessors on a function value (`Object.defineProperty(Fn, 'x', {get})`,
    /// which is how `static get x(){}` is desugared on a class).
    static MUTATION_OBSERVERS: std::cell::RefCell<Vec<Value>> = std::cell::RefCell::new(Vec::new());
    static PENDING_MUTATION_OBSERVERS: std::cell::RefCell<Vec<Value>> = std::cell::RefCell::new(Vec::new());
    static SYMBOL_COUNTER: std::cell::Cell<u64> = std::cell::Cell::new(0);
    static SYMBOL_REGISTRY: std::cell::RefCell<std::collections::HashMap<String, (u64, Option<Rc<str>>)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static SYMBOL_KEY_FOR: std::cell::RefCell<std::collections::HashMap<u64, Rc<str>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static SYMBOL_META: std::cell::RefCell<std::collections::HashMap<u64, Option<Rc<str>>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static SYMBOL_WELL_KNOWN: std::cell::RefCell<std::collections::HashMap<String, (u64, Option<Rc<str>>)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    pub(crate) static GETTER_DEPTH: std::cell::Cell<u32> = std::cell::Cell::new(0);
    /// The callee expression of the `Expr::Call` currently being evaluated, so
    /// error traces report the real callee rather than a stale `LAST_CALLEE`.
    pub(crate) static CURRENT_CALLEE: std::cell::RefCell<Option<String>> =
        std::cell::RefCell::new(None);
}

thread_local! {
    /// Cached SF_DEBUG_HOIST / SF_DEBUG_ENTER watch name (avoids an env lookup
    /// on every identifier/call).
    static DEBUG_WATCH: std::cell::RefCell<(bool, String)> = const { std::cell::RefCell::new((false, String::new())) };
}

/// The identifier name watched by SF_DEBUG_HOIST / SF_DEBUG_ENTER, or None.
/// Cached after the first call so the hot paths stay cheap.
pub(crate) fn debug_watch() -> Option<String> {
    DEBUG_WATCH.with(|c| {
        let mut b = c.borrow_mut();
        if !b.0 {
            b.1 = std::env::var("SF_DEBUG_HOIST")
                .or_else(|_| std::env::var("SF_DEBUG_ENTER"))
                .unwrap_or_default();
            b.0 = true;
        }
        if b.1.is_empty() {
            None
        } else {
            Some(b.1.clone())
        }
    })
}

const MAX_DEPTH: usize = 256;

impl<'a> Interpreter<'a> {
    pub fn new(ctx: &'a dyn Context) -> Self {
        let mut interp = Interpreter {
            ctx,
            global: Scope::new(None),
            this: None,
            depth: 0,
            stack_floor: stack::floor(),
            microtasks: std::collections::VecDeque::new(),
            module_exports: None,
            module_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            profile: Profile::default(),
            ic: None,
            current_module: None,
            last_module: None,
            bound_label: None,
            current_loop_label: None,
            last_call_line: 0,
            last_call_offset: 0,
            call_stack: Vec::new(),
            current_module_rc: None,
            step_budget: u64::MAX,
            await_suspends: false,
            settling_host: false,
            pumping_async: false,
            pump_host_on_await: true,
            microtask_deadline: None,
            pending_throw: None,
            new_target: None,
            native_construct: false,
            builtin_eval: None,
            thrown_values: Vec::new(),
            roots: gc::RootSet::new(),
        };
        #[cfg(feature = "count-alloc")]
        gc::install_alloc_probe();
        interp.install_builtins();
        interp
    }

    /// Install core language built-ins (Promise, etc.) into the global env.

    /// Drain the microtask queue (run all queued promise reactions).


    /// Create a new pending promise.

    /// Resolve a promise with a value, fulfilling or adopting thenables.

    /// Reject a promise.

    /// Attach handlers to a promise, handling the already-settled case.

    /// Enqueue reactions for a now-settled promise.

    /// The global environment (for defining globals from the host).

    /// Immutable access to profiling counters.

    /// Invoke a callable value with an explicit `this` and arguments. Used by
    /// the host (event dispatch, timers) to call JS callbacks.

    /// Run a program in the global scope, returning the last expression value.
    /// Microtasks (promise reactions) are drained before returning, and a
    /// trailing expression statement is re-read afterward so `run` observes
    /// post-microtask state (a REPL convenience, not core JS semantics).

    thread_local! {
        static LAST: RefCell<Option<Value>> = const { RefCell::new(None) };
    }



    /// Set a watchdog budget for synchronous interpreter steps. Used by the
    /// embedding page to bound a misbehaving script instead of hanging.




    /// Evaluate a call argument, expanding spread of arrays into the arg list.






    // ----- Member access -----




    /// Schedule queued MutationObserver callbacks as microtasks.
    ///
    /// The observer's record queue is *not* drained here: the spec only queues
    /// a single "notify" microtask per observer, and the queue is read (and
    /// emptied) when that microtask actually runs. That way a synchronous
    /// `takeRecords()`/`disconnect()` before the microtask still observes and
    /// clears the records.


    // ----- Calls -----



    /// Hoist function declarations and `var` names to the top of a scope.
    ///
    /// `var` is function-scoped, so a `var x` nested inside any block, `if`,
    /// loop, `try` or `switch` within the body still belongs to *this* scope.
    /// Missing that lets an inner `x = ...` assignment write through to an
    /// outer closure binding of the same name (which is how a minified React
    /// helper silently clobbered a module-level function).





    // ----- Promises -----


    /// Register reactions on a promise and wire the chained promise (the
    /// `then` primitive). When `p` settles, run the handler and settle
    /// `chained` with its result (or the rejection reason).

    /// Run a reaction handler and settle the chained promise.

    /// Await a value: if it's a fulfilled promise, return its value; if
    /// rejected, propagate as an error; pending is treated as undefined (M4
    /// does not suspend).

    // ----- Modules (M4 subset) -----




    /// Evaluate a module source with `url` as the current module (for relative
    /// import resolution), returning its exports object.

    /// Resolve a module specifier relative to the current module URL.

    /// Set the current module URL (for relative imports).
    /// Public member lookup for hosts driving custom-element lifecycle.
    pub fn host_get_member(&mut self, o: &Value, key: &str) -> Result<Value> {
        self.get_member(o, key)
    }

    /// Set a property on a function value. Function statics live in the
    /// interpreter's function table (not in an object), so host code that
    /// builds a function with statics (e.g. the `jQuery` stub's `$.fn`) must go
    /// through this instead of `Object::set`.
    pub fn set_function_property(&mut self, f: &Value, key: &str, v: Value) -> Result<()> {
        self.set_member(f, key, v)
    }

    /// Collect if the allocation policy says so. Called at the interpreter's
    /// safepoints: between top-level statements, at a user call's return and at
    /// the end of a run or a microtask drain.
    pub(crate) fn gc_safepoint(&mut self) {
        if !gc::collection_due() {
            return;
        }
        self.push_roots();
        gc::report_roots(&self.roots);
        gc::collect_slice();
        self.roots.clear();
    }

    /// Run one collection pass now, whatever the allocation policy says.
    pub fn collect_garbage(&mut self) -> gc::GcStats {
        self.push_roots();
        gc::report_roots(&self.roots);
        let stats = gc::collect();
        self.roots.clear();
        stats
    }

    /// Fill the root set with every container this interpreter still needs.
    ///
    /// The cycle collector already keeps these — a reference from a field of
    /// this struct is an external count it cannot subtract — so filling the set
    /// changes no result. What it adds is the explicit list a marking pass
    /// starts from, which is the whole point of ADR 0042 step 3.
    ///
    /// Not here, and not reachable from this file: operand temporaries and call
    /// frames are Rust locals in `eval.rs`, the microtask queue is a boxed
    /// closure whose captures no type can enumerate, and native functions keep
    /// their captures opaque. Those stay roots by the count-subtraction rule.
    fn push_roots(&mut self) {
        self.roots.clear();
        self.roots.push_scope(&self.global);
        if let Some(v) = &self.this {
            self.roots.push_value(v);
        }
        if let Some(v) = &self.module_exports {
            self.roots.push_value(v);
        }
        if let Some(v) = &self.pending_throw {
            self.roots.push_value(v);
        }
        if let Some(v) = &self.new_target {
            self.roots.push_value(v);
        }
        if let Some(v) = &self.builtin_eval {
            self.roots.push_value(v);
        }
        if let Some((_, _, _, v)) = &self.ic {
            self.roots.push_value(v);
        }
        if let Ok(cache) = self.module_cache.try_borrow() {
            for v in cache.values() {
                self.roots.push_value(v);
            }
        }
        for (_, v) in &self.thrown_values {
            self.roots.push_value(v);
        }
    }

    /// The container accounting: live counts by kind, allocations, collections
    /// and the reclaimed total.
    pub fn gc_stats(&self) -> gc::GcStats {
        gc::stats()
    }

    /// Mark a constructor as a registered custom element class.
    pub fn mark_custom_element(&mut self, ctor: &Value, tag: &str) {
        if let Ok(proto) = self.get_member(ctor, "prototype") {
            if let Value::Object(o) = proto {
                o.borrow_mut().set("__customTag", Value::string(tag));
            }
        }
    }

}

/// Whether a statement is a loop (or the `for`-desugar wrapper — `NoScopeBlock`
/// for `var`/expression inits, `Block` for lexical `let`/`const` inits — that
/// wraps one), so a label on it binds `break`/`continue label` to that loop.

mod util;
mod proto;
mod json;
mod objects;
mod strings;
mod collections;
mod dates;
mod clone;
mod records;
mod codecs;

pub(crate) use util::*;
pub(crate) use proto::*;
pub(crate) use json::*;
pub(crate) use objects::*;
pub(crate) use strings::*;
pub(crate) use collections::*;
pub(crate) use dates::*;
pub use clone::*;
pub use records::*;
pub(crate) use codecs::*;
