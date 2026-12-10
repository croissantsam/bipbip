# 0042 — Garbage collection: reference counting, cycle collection, and the road to a tracing heap

Status: accepted (2026-12-07). Steps 0 and 1 are implemented; steps 2–8 are the
plan, not a claim.

## Context

The JavaScript runtime keeps every container in an `Rc`:

```rust
pub enum Value {
    Undefined, Null, Bool(bool), Number(f64),
    String(Rc<str>), Symbol(u64, Option<Rc<str>>),
    Object(Rc<RefCell<Object>>),
    Function(Rc<Function>),
    Promise(Rc<RefCell<Promise>>),
}
pub type Env = Rc<RefCell<Scope>>;
```

There is no heap, no root set, no write barrier, no live-object counter and no
bytecode: the evaluator is tree-walking and its temporaries live in Rust frames
(`runtime/eval.rs`, `runtime/exec.rs`). Reference counting cannot free a graph
that reaches itself, and the commonest such graph is a declaration bound in the
scope it closes over:

```js
function make(){ function C(){} C.prototype.marker = 1; } make();
/* frame -> C -> closure -> frame outlives the call */
```

Measured on `e94b7ed`, release, one interpreter, 100 000 calls: **+142 864 KB of
RSS, 1 463 bytes per call**, against **+48 KB** for the same program with the
cycle broken by hand (`docs/standards/js.md`, `docs/security/threat-model.md`).
The renderer is capped at 1 GiB and killed past it, so this leak is a way to get
a page killed, not a slow drift. A long-running page cannot be trusted without a
collector, and no conformance or performance claim is meaningful while the heap
grows without bound.

The constraint that shapes everything below is that a **tracing** collector
cannot be written against this evaluator. Roots would be Rust stack frames, and
a shadow stack is unmaintainable: one missed temporary is a silent
use-after-free.

## Decision

1. **Keep reference counting as the primary lifetime mechanism, and add a
   non-tracing cycle collector on top of it.** `Rc` frees acyclic garbage
   immediately, which the interpreter depends on (scopes die per call, promises
   per reaction); a full tracing collector would replace that with nothing
   better today and would need the VM first.
2. **Every container is created through one funnel.** `runtime/gc.rs` exposes
   `object()`, `function()`, `scope()` and `promise()`; all 16 `Rc::new(RefCell::new(`
   sites and the 343 `Function::` allocations in the crate go through them. Each
   allocation pushes a `Weak` handle into a per-thread registry and bumps exact
   counters: live containers by kind, total allocations, collections, reclaimed
   containers and a `size_of` floor for bytes. This is step 0 of the plan and the
   precondition of every later step: nothing is claimed without a counter.
3. **Collect cycles by trial deletion (Bacon–Rajan), using `Rc::strong_count` as
   the external-reference count.** A pass takes the registry as the candidate
   set, enumerates each candidate's outgoing edges, subtracts the internal edges
   that land on a candidate, and marks everything reachable from a candidate
   whose count is not fully accounted for internally. Every remaining candidate
   is garbage: its slots are cleared so the counts fall to zero.
4. **Roots are the external `Rc` references — there is no root set to declare.**
   A Rust local, an interpreter field (`global`, `this`, `ic`, microtasks), a
   thread-local host table, a value captured by a native closure, a container the
   pass does not enumerate: each is a real strong reference and therefore a
   root. The pass can only ever be *too conservative*: it subtracts an edge only
   when it read that edge out of a candidate's own slot.
5. **Collect at safepoints, not per call, on an adaptive budget, and bound the
   work of a pass by a window.** The safepoints are a returning user call, the end
   of a microtask drain and the end of a run. The budget is the live container
   count clamped to 10 000–100 000 allocations, because a pass is linear in what
   it examines: collecting every 10 000 allocations on a heap of a million
   containers would cost more than the allocations it amortises. The pass itself
   examines at most `SF_GC_SLICE` candidates (20 000 by default) from a rotating
   cursor, prunes a window of the registry of the same order, and refuses to read
   more than 16 384 slots of one container, so the pause follows the window and
   not the heap: 57–69 ms at 1 M live containers before the bound, 0.9–1.0 ms
   after (`gc_probe pause`, `docs/standards/gc.md`). A candidate left outside the
   window is a reference the pass did not read, which keeps its target alive —
   the same safe direction as everything else — so the cost of the bound is
   coverage: a garbage cluster wider than one window waits for an explicit
   `collect_garbage()`, which walks the whole heap and is O(live).
   `SF_GC_THRESHOLD` pins the budget, `SF_GC_SLICE` the window,
   `SF_GC_STRESS=1` collects at every safepoint, `SF_GC_STATS=1` prints the
   counters.
6. **`Drop` keeps no semantics of its own, and the collector uses none.** The one
   `Drop` with meaning is `Drop for Function`, which removes the function's
   prototype/static table entry; the collector never relies on it to decide
   liveness, and a collected function's entry goes when the function goes.
7. **Identity is `Object::uid`, never an address.** Addresses appear only inside
   a single pass, where every candidate is held alive by the pass itself. Nothing
   outside may key a cache or a table on a pointer that can be recycled — the
   inline cache stays keyed on `(uid, key, version)`.

## Architecture target

The target is a runtime comparable to V8, and it is reached in the order below.
Skipping a step is not an option: each one is what makes the next one provable.

### Representation

- `Value` at 16 bytes: tagged SMI for integers, tagged heap pointer, boxed `f64`
  or NaN-boxing. Today's `enum` is at least 24 bytes and every variant carries an
  `Rc`; it does not survive a heap.
- `Heap` owned by the interpreter: object arena, `ObjId(u32)`, free list,
  generations (nursery semi-space plus old mark-sweep or Immix).
- `Handle<T>`: a rooted reference registered in a `HandleScope`. Any value that
  survives a safepoint is a handle.
- `RootSet` per interpreter: global, VM operand stack, frames, microtasks,
  timers, listeners, `MODULE_CACHE`, symbol registry, thread-locals, host roots.

### Collector

- Nursery: copying (Cheney), bump-pointer allocation, promotion at survival.
- Old generation: non-compacting mark-sweep first (so `uid` and the inline cache
  survive), then compacting/Immix if fragmentation justifies it.
- Incremental marking with write barriers and a remembered set; pause p99 < 5 ms.
- Finalization: real `WeakRef`, `FinalizationRegistry`, `WeakMap`/`WeakSet`, and
  host finalizers (dead DOM wrappers) off the collection path.

### Execution

- AST → bytecode compiler and an explicit operand-stack executor: the condition
  for both visible roots and a JIT.
- Polymorphic inline caches keyed on object shape, invalidated by `version`.
- Shapes with transitions and elements kinds (packed/holey × SMI/double/object)
  replacing `HashMap` + `order` on the hot path.
- JIT: baseline (1:1 translation of the bytecode) before any optimizing tier, and
  mandatory deoptimization from the first speculation.

### Order, and why

1. Instrument (nothing is provable without counters).
2. Cycles on `Rc` (immediate gain, low risk).
3. Bytecode (visible roots, base of the JIT).
4. Heap + tracing GC.
5. Generational/incremental.
6. Baseline JIT, then an optimizing tier.
7. Conformance and hardening throughout.

## What is implemented today

`runtime/gc.rs`, `tests/gc.rs`, `examples/gc_probe.rs`, and the funnels in
`value.rs`, `runtime.rs`, `runtime/proto.rs`, `runtime/promise.rs`,
`runtime/generator.rs`:

| Piece | Status |
|---|---|
| Allocation funnel + registry + exact counters (step 0) | done |
| Trial-deletion cycle collector, safepoints, adaptive budget (step 1) | done |
| Finalization hooks, `WeakRef`, real `WeakMap` (step 5) | not started |
| Compact `Value`, `Heap`, `ObjId`, `Handle`, `RootSet` (step 3) | not started |
| Bytecode VM and explicit frames (step 2) | partial — the compiler and stack VM exist for the pure subset (ADR 0043); the frame is a flat slot vector, not a traced frame |
| Generational/incremental marking, write barriers (step 4) | not started |
| JIT (step 6) | not started |
| test262/WPT harnesses (step 7) | not started |

Measured the same day, release, one interpreter (`docs/standards/gc.md` has the
raw output): the 100 000-call leak above grows **2 128 KB** instead of
**142 864 KB**; the witness grows 432 KB and a pass reclaims 0 containers on it; a
20 s sustained run (19.47 M calls) grows 2 736 KB; a 30 s sampled run holds RSS at
7 344 KB over 31.5 M calls. Five of the six documented cycle shapes return to
baseline. A suspended generator is still not collected (its continuation is a
Rust closure; its state is a `uid`-keyed thread-local). The pause is bounded by
`SF_GC_SLICE`, not by the heap: 0.8–1.0 ms at 100 k, 300 k and 1 M live
containers, against 6.4 / 17.2 / 60 ms for a pass over the whole heap.

## Consequences

- **Good.** Long-running pages stop growing on the shapes that matter, and the
  engine now has the counters every later step is measured with. Nothing about
  the language's observable behaviour changed: the full `swiftforge-js`,
  `swiftforge-webapi`, `swiftforge-page` and `swiftforge-ffi` suites pass, and a
  stress mode that collects at every safepoint computes the same answers as the
  default policy (`tests/gc.rs::a_program_computes_the_same_under_stress_collection`).
- **Cost.** The bookkeeping is per allocation, and the pass trades coverage for
  a bounded pause (a cluster wider than one window needs an explicit collection).
  Against `main` in the same release profile: +10.6 % on a non-leaking
  closure loop (566 → 627 ns per call) and +12.9 % on an allocation-heavy literal
  loop (800 → 903 ns). The plan's `≤ 2 %` budget for step 1 is **not met and not
  demonstrated**: Speedometer was not run, because `/tmp/speedo` is absent and its
  tests skip. Step 2 (bytecode, so the per-node work goes away) and step 3 (a real
  heap, where an allocation is a pointer bump instead of four `Rc` words plus a
  registry entry) are where that cost is supposed to go.
- **A dead handle has to be cleared at the rate the program creates it.** One
  `Weak` per container is what makes the candidate set exact, and a live `Weak`
  keeps the container's memory reserved, so the registry needs a prune even when
  no collection runs. Pruning on a rotating cursor at a fixed rate does not scale:
  measured at 1 M live containers under churn, **+1.13 GB** of RSS sat in handles
  the cursor had not reached yet, while the registry held exactly the live
  containers and the pass reclaimed nothing — the containers were dead, their
  handles were simply still registered. The prune now visits the handles added
  since the previous tick (one `Weak::strong_count` per allocation, proportional
  to how fast shells appear rather than to how long a lap of the registry takes),
  plus a rotating sweep for containers that die old: **+8.2 MB** on the same
  run. `gc_probe churn` and
  `tests/gc.rs::the_periodic_prune_keeps_up_with_a_churning_heap` pin it.
  The rotating window is sized by the backlog it observed (tracked × dead
  fraction / 4, floored at 128 and capped at 4 096 positions per tick) and shared
  by vector size, because the opposite case — a program that drops a million
  containers in one statement — otherwise waits for a lap of the registry: 1 M
  handles cleared in **60 000 allocations** instead of 4.66 M (80 000 instead of
  7.96 M with the passes pinned off), on a tick every 512 allocations. That tick
  frequency is the measured latency decision: a 4 096-allocation tick paid its
  up-to-4 096-handle tail batch in one allocation, which floored the tick at
  0.12–0.14 ms whatever the sweep cap; at 512 allocations the tail is ≤ 512
  handles, the sweep still gets 4 096 positions (8 per allocation, so recovery got
  faster, not slower), and the mean tick is ~0.1 ms (3.9 µs on a stable heap)
  against 137 µs before. One tick per run still takes 7–11 ms at every cap and
  tick tried (it does not scale with the window, so it is the allocator, not the
  prune); `gc.md` reports it rather than hiding it. `gc_probe drop` and
  `tests/gc.rs::the_rotating_sweep_clears_handles_dropped_in_one_go` pin it.
- **Rejected alternatives.** A shadow stack over Rust frames (unmaintainable, one
  omission is a silent use-after-free). Per-call collection (measured at +1.8 % to
  +2.5 % on the `spike/cycle-collector` attempt and it only recognised
  self-cycles). Keeping the `spike`'s `release_self_cycles` heuristic instead of a
  registry pass (it misses every shape whose cluster is not a self-contained
  frame, and cannot count anything).
- **Where the next step touches other crates.** `swiftforge-webapi` allocates DOM
  wrappers and holds listeners, timers and observers; `swiftforge-ffi` hands
  objects to the shell; `swiftforge-browser` caps renderer memory. Today all of
  them are automatically external roots, so no change is needed — but step 3 has
  to declare them as a real `RootSet` and give wrappers a finalizer, or a tracing
  heap will free what the host still holds.

## References

- Bacon & Rajan, *Concurrent Cycle Collection in Reference Counted Systems*
  (ECOOP 2001).
- `docs/standards/gc.md` — the matrix, the thresholds, the measurements, the
  remaining leaks.
- `docs/standards/js.md` — "Execution model", where the language-level claim
  lives.
