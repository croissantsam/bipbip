# 0050 — The execution model is rewritten in five steps, each with a measurement gate

Status: accepted (2026-12-10). Step 0 is done: the accounting harness exists and
four suites are measured (`docs/performance/suite-stage-budget.md`). They spend
86.5–99.7 % of their wall time in script work and under 1 % in DOM, and layout
and paint are **zero**, because the Speedometer harness never renders a frame.
So the order below stands.

**Step 1 is started, not finished.** `Interpreter::run_program` runs the
bytecode VM for every program the compiler accepts and the tree walker for the
rest. The executor holds explicit `Frame`s (chunk, pc, slot base, `this`,
closure) on a shared slot stack, and **a call to a compiled function pushes a
frame in that loop** rather than re-entering the walker: function declarations
and anonymous function and arrow expressions compile into chunks of their own,
parameters bind to the leading slots, `return` pops the frame and leaves its
value on the caller's operand stack, and free names resolve through the closure
the function was built in. The trailing pure read after the microtask drain is
re-run from the chunk in the same slots.

A chunk is one allocation: `compile` answers an `Rc<Chunk>`, the executor holds
`Rc`s in its frames, and `Chunk` is not `Clone`, so compiling once and running
many times copies no instruction (and neither does a function body, which
`Chunk::functions` shares).

Evidence: the whole `swiftforge-js` (27 test binaries), `swiftforge-webapi` and
`swiftforge-page` suites pass, the oracle corpus agrees unchanged, and three
Speedometer verdicts are unchanged (`TodoMVC-JavaScript-ES5`, `-jQuery`,
`-Lit-Complex-DOM`: OK, 3/3 each). `tests/bytecode.rs::
a_call_pushes_a_frame_and_recursion_stays_in_the_loop` pins a recursive call at
five frames, and `run_takes_the_vm_for_a_program_in_the_subset` pins the path.

What is still missing before the gate closes:

- modules, which enter through `run_module_source` and stay on the walker, so
  most suite scripts still walk;
- the constructs the compiler still refuses: `new`, object and array literals,
  `try`, `switch`, classes, generators, `await`, labels, `for..in`/`for..of`;
- nested functions inside a compiled body (the inner closure would capture
  slots it cannot see), named function expressions, `arguments`, and `this` in
  an arrow: each keeps its whole program on the walker;
- stack traces do not yet name a VM frame.

No speed claim is made. Steps 2–5 are not started.

## Context

ADR 0042 accepts reference counting plus a cycle collector as the lifetime
mechanism and names bytecode, a heap, shapes and caches as the road to a faster
runtime. ADR 0043 accepts a bytecode tier. Both are in the tree; a page is still
slow, and the reports (`docs/performance/speedometer-run.md`) show suites at 52 s
(`TodoMVC-Lit-Complex-DOM`) and 40 s (`Perf-Dashboard`) against Chrome.

The reason is not one missing feature. It is that **no layer of the execution
model holds a fact the next layer needs**, and the code shows it:

1. **Names are resolved at run time.** `Interpreter::eval_ident`
   (`runtime/eval.rs:499`) calls `Scope::get`, which hashes the name in one
   `HashMap` per scope on the path, then asks the host, then `window`. A loop
   body pays that per iteration. Nothing is resolved when the program is read.
2. **Properties are a hash map plus a list.** `Object` (`value.rs:125`) owns
   three `PropMap`s and an `order: Vec`. `set` scans `order` (`has_own`), then
   allocates the key twice (`order.push(key.to_string())` and
   `props.insert(key.to_string())`). There is no shape, so a read cannot be
   turned into a slot index, and a write cannot be known to be a plain store.
3. **Every member read reaches the host first.** `get_member`
   (`runtime/member.rs:41`) calls `self.ctx.get_prop` before it looks at the
   object, so a pure-JS access crosses a dynamic trait call. The RegExp path in
   the same function then reads `__isRegExp` out of the map by name.
4. **The inline cache is one global entry.** `Interpreter::ic`
   (`runtime.rs:296`) is `Option<(u64, String, u64, Value)>`: one cached
   (object, key) pair for the whole interpreter, keyed with an allocated
   `String`. A page alternates between thousands of sites, so it misses.
5. **Every value copies by reference count.** `Value` carries `Rc` in five of
   its nine variants, and every container allocation goes through
   `runtime/gc.rs`'s registry with a `Weak` handle and per-allocation
   bookkeeping. ADR 0042 measured that bookkeeping at +10.6 % and +12.9 % on two
   microbenchmarks.

The bytecode tier does not remove these costs, and that is why the gap stays
architectural. ADR 0043 compiles **all-or-nothing** over a subset that refuses
every call, every member access and every closure. Any real page script has
calls, so almost no script uses it. Its frame is a flat `Vec<Value>` with no
environment record, so it cannot host a closure; and because the frame is not an
explicit root set, it cannot be the base of a tracing collector either. Extending
the subset one node kind at a time would keep the frame, and the frame is the
thing that limits the next four steps.

The measured starting point for step 0 is in
`docs/performance/suite-stage-budget.md`: the time of a suite split into script,
DOM property and method calls, style, layout, display list and paint.

## Decision

Rewrite the execution model in this order. Each step has a gate; a step that does
not open its gate does not merge. **No step changes observable JavaScript
behaviour**, and the tree walker stays as the oracle until the last step that
removes it.

### Step 0 — Attribute the time before changing anything

Add an opt-in accounting mode (`InteractivePage::set_stage_budget(true)`) that
sums, over a page's life: script-entry time, DOM call time (the four host
funnels in `swiftforge-webapi`: node `get_prop`, `set_prop`, `call_method`,
`DOMHandle::call_static`), and the existing `FrameStages` of every render. The
Speedometer harness prints the split for a suite under `SF_STAGE_BUDGET=1`.

Why first: the plan's next three steps are only worth their risk if script and
DOM dominate a slow suite. If a suite is layout- or paint-bound, a faster
interpreter changes nothing on it, and the effort belongs to
`docs/performance/frame-stages.md` instead.

**Gate.** One documented run of at least two suites, with the split, the date,
the profile and the limits. The largest bucket is named. If layout plus paint is
the largest bucket on the slow suites, this ADR's order is revised before step 1
starts.

### Step 1 — Explicit call frames, and bytecode as `run`'s only path

Replace the tree walker as the path a program runs on. A program is compiled to
`Code` (constant pool, slot count, instruction stream). `Interpreter` owns
`Vec<CallFrame> { code: Rc<Code>, pc: usize, slots: Range<u32> }` over one operand
stack. Each identifier is resolved at compile time to a frame slot, an upvalue
index or a global name; the scope `HashMap` walk disappears from the hot path.
A closure captures an environment record only when it outlives its frame.

The subset grows to cover calls, member access, closures, `new`, classes,
`try`/`switch`, generators and `await`, because the frame can host them. The
walkers stay for `eval` of a program that cannot compile, and as the oracle.

**Gate.** `Interpreter::run` is the VM on the whole workspace suite, and the
31-program oracle corpus plus `tests/bytecode.rs` still agree with the walker.
No suite verdict changes in `speedometer_full` (same 14 of 20, same failures). A
timed before/after on two suites from step 0, recorded in
`docs/performance/suite-stage-budget.md`.

### Step 2 — A heap, and a `Value` that is a handle

Move containers out of `Rc<RefCell<Object>>` into an arena owned by the
`Interpreter`: `ObjId(u32)`, a free list, and `Value` at 16 bytes with tagged
integers. `Object` methods keep their names; the storage moves. Declare the
`RootSet` the arena makes possible: global, operand stack, frames, microtasks,
timers, listeners, module cache, host wrappers.

**Gate.** Every allocation funnel in `runtime/gc.rs` reports through the same
counters before and after; the allocation count per suite does not rise; the
whole suite passes; the cycle-collector tests still hold on the new storage (the
collector reads the arena instead of the registry).

### Step 3 — Shapes, so a property access is a slot

Replace `props` + `getters` + `setters` + `order` with a `Shape`: an ordered key
list plus a transition table shared by every object that grew the same way, and
a `Vec<Value>` of slots on the object. A read of a key the shape knows is an
index; a write to an existing key is a store and no allocation. `version`
becomes the shape identity, so a cache invalidates on a transition, not on every
write. Prototype lookups walk shapes, and the "not found" answer is cached like a
hit.

**Gate.** A microbenchmark in `swiftforge-bench` pins get/set cost and allocation
count on three shapes (monomorphic, polymorphic, megamorphic), before and after.
The property-order tests (`Object.keys`, `for..in`, `JSON.stringify`) pass
unchanged. A suite run shows the split from step 0 move, and no verdict changes.

### Step 4 — Inline caches per call site, not per interpreter

Give each member access, call and store its own cache in `Code`, keyed on the
shape pointer: monomorphic first, then a small polymorphic list, then the
generic path. A store cache also records that the object has no setter, no
`assign_hook` and is not frozen, so the write skips those checks. The cache is
cleared on a shape transition, never on an address.

**Gate.** The `ic_hits`/`ic_misses` counters in `Profile` are reported per suite:
hit rate on a framework suite must be a majority, and a cache that misses more
than it hits is deleted, not tuned. No verdict changes.

### Step 5 — The host boundary stops being on the fast path

A host object carries its class in its shape, and its members are installed once
on a class prototype, so a DOM property read is served by the engine's normal
member path and cached like any other. `Context::get_prop` is then consulted only
for a miss, not for every access. Node identity (`__nodeId`/`__docKey` read in
`Value::strict_eq`) becomes a field of the object, so `===` is one comparison.

**Gate.** The DOM share from step 0 falls on the same suites, the webapi and page
suites pass, and the `Context` trait keeps its current shape for host objects
that are not DOM nodes (the FFI has no new call).

## Non-goals

- **No JIT.** The target is a fast interpreter: slots, shapes and caches. A
  baseline JIT stays step 6 of ADR 0042 and is not ordered here.
- **No behaviour change.** Every step is proven against the existing suite and
  the oracle corpus. A step that changes an answer is wrong, not faster.
- **No new crate.** All of this is the `swiftforge-js` family (ADR 0047). The
  new files split by responsibility — `heap.rs`, `shapes.rs`, `vm/` — to stay
  under the 1000-line rule.
- **No Speedometer claim** until all 20 suites answer and a run is recorded.

## Consequences

- **Good.** Each step is independently reversible and has a number attached. The
  order follows the dependency: roots need frames, caches need shapes, shapes
  need a heap that can hand out stable ids, and the host boundary is only worth
  moving once the member path is cheap.
- **Cost.** Step 2 touches every `Value::Object` construction in the engine and
  the web API's wrappers; step 3 rewrites the object model under every builtin;
  step 4 asks each call site to carry state. That is the largest change this
  crate has taken since the interpreter was written.
- **Risk.** A tracing heap with a wrong root is a use-after-free. Steps 1 and 2
  are ordered so the root set exists and is exercised before anything depends on
  it, and the cycle collector's stress mode is the check.
- **What this does not fix.** A suite whose time is in layout or paint stays slow
  after all five steps. Step 0 is what says whether that is the case.

## References

- ADR 0042 — `docs/decisions/0042-garbage-collection.md`.
- ADR 0043 — `docs/decisions/0043-bytecode-tier.md`.
- ADR 0047 — a crate owns one family.
- `docs/performance/suite-stage-budget.md` — the step 0 run.
- `docs/performance/speedometer-run.md` — the verdicts and totals a gate reads.
