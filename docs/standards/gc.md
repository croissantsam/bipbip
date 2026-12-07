# Garbage collection matrix

Status: **reference counting plus a non-incremental cycle collector** — step 0
(allocation accounting) and step 1 (cycle reclamation) of ADR 0042. There is no
heap, no tracing collector, no compaction, no write barrier and no finalizer yet.
Every number below comes from a command in "Reproducing", run on 7 December 2026
on `e94b7ed` + this work, release profile, Apple Silicon.

## What runs today

| Capability | Status | Where | Evidence |
|---|---|---|---|
| One allocation funnel for objects, functions, scopes, promises | ✅ | `runtime/gc.rs` (`object`, `function`, `scope`, `promise`), used from `value.rs`, `runtime.rs`, `runtime/proto.rs`, `runtime/promise.rs`, `runtime/generator.rs` | the counters move with allocation; `tests/gc.rs::the_counters_follow_the_leaking_program_liveness` |
| Exact live counts by kind, total allocations, collections, reclaimed, `size_of` byte floor | ✅ | `Interpreter::gc_stats()`, `swiftforge_js::gc_stats()` | the probe prints them after every run |
| `SF_GC_STATS=1` prints the counters on every pass | ✅ | `gc::collect` | `SF_GC_STATS=1 gc_probe control 5000` |
| Cycle collection over objects, functions, scopes, promises | ✅ | `gc::collect` (trial deletion) | `tests/gc.rs::the_five_cycle_shapes_are_reclaimed` |
| Safepoints: returning user call, microtask drain, end of run | ✅ (non-preemptive) | `runtime/calls.rs`, `runtime/promise.rs`, `runtime/exec.rs` | `tests/gc.rs::a_program_computes_the_same_under_stress_collection` |
| Adaptive allocation budget, `SF_GC_THRESHOLD`, `SF_GC_STRESS` | ✅ | `gc::threshold`, `gc::set_threshold`, `gc::set_stress` | probe `sustained`/`watch` vs pinned thresholds |
| Reclaimed containers have their slots cleared (`props`, `elements`, `proto`, `boxed`, `proxy`, scope bindings, promise reactions) | ✅ | `sweep_object`, `sweep_scope`, `sweep_promise` | the leak probe's flat RSS |
| Function tables (`FnEntry`) treated as edges of their function | ✅ | `runtime/proto.rs::fn_entry_values` | `class+method` and `class+static` shapes |
| Dead `Weak` handles pruned every 4 096 allocations | ✅ | `Registry::prune` | control probe: 368 KB instead of 7.4 MB |
| `WeakRef`, `FinalizationRegistry`, `WeakMap`/`WeakSet` semantics (step 5) | ❌ | — | `WeakMap` entries are still strong; `js.md` row unchanged |
| Tracing heap, `ObjId`, `Handle`, `HandleScope`, `RootSet` (step 3) | ❌ | — | needs the bytecode VM (step 2) first |
| Generational / incremental marking, write barriers, p99 pause target (step 4) | ❌ | — | a pass is one linear stop-the-world walk |
| Bytecode VM, JIT (steps 2 and 6) | ❌ | — | tree-walking evaluator, monomorphic inline cache |
| test262 / WPT harnesses (step 7) | ❌ | — | no suite is wired |

## How a pass works

1. **Candidates.** The thread-local registry holds one `Weak` per container. A
   pass prunes the dead handles, then takes one strong reference per survivor so
   nothing else can free it mid-pass. It records each candidate's
   `Rc::strong_count` **before** its own reference exists.
2. **Edges.** Every candidate's own slots are read: object `props`/`getters`/
   `elements`/`proto`/`boxed`/`proxy`; a function's `closure` plus the values in
   its `FnEntry` (prototype object, statics, accessors); a scope's bindings,
   `arguments` and parent; a promise's value, reactions and properties.
3. **External counts.** Each edge that lands on a candidate is subtracted from
   that candidate's count. What remains is a reference from outside the
   candidate set — a Rust local, an interpreter field, a thread-local table, a
   native closure's captures: a root. A count lower than the internal edges (a
   slot read twice, a borrow that failed) is treated as a root rather than
   trusted.
4. **Mark, then sweep.** Everything reachable from a root is live. Every other
   candidate has its slots cleared, and the `Rc` counts fall to zero. A
   `Rc<Function>` is immutable, so its `closure` edge is never cleared: it goes
   when the scope that binds it is cleared, or when its last external holder
   releases it.

The pass can only be too conservative. It never subtracts a reference it did not
read out of a candidate's own slot, so live data cannot be freed by mistake.

## Measurements

`examples/gc_probe.rs`, all numbers from one process each.

| Run | Command | Result |
|---|---|---|
| Leak, before this work (`e94b7ed`) | `gc_probe leak 100000` | **+142 864 KB** (139.5 MiB), **1 463 B/call** |
| Leak, now | `gc_probe leak 100000` | **+2 512 KB (2.5 MB)**, **26 B/call**, flat after 25 000 calls |
| Witness, before | `gc_probe control 100000` | +48 KB |
| Witness, now | `gc_probe control 100000` | **+368 KB**, `reclaimed=0` — the collector has nothing to reclaim |
| Sustained 20 s | `gc_probe sustained 20` | 19 660 000 calls, **+2 752 KB**, 11 794 passes, 58 981 686 containers reclaimed |
| Sampled 40 s | `gc_probe watch 40 /tmp/gc-watch.csv` | RSS **7 296 KB flat** for the whole run, 42 910 879 calls, `result=ok` |
| Shape: block | `gc_probe shapes 20000` | 829 → **207 containers** after a pass |
| Shape: `class` + method | same | 707 → **207** |
| Shape: `class` + static only | same | 707 → **207** |
| Shape: object literal capturing the function | same | 603 → **207** |
| Shape: `for..of` binding | same | 1 427 → **207** |
| Shape: suspended generator | same | 80 612 → **80 612** — **still leaks**, see below |

The final leak run's own counters: `objects=1037 functions=1201 scopes=1017
promises=0 live_bytes=484552 alloc=606211 collections=60 reclaimed=299952`, in
111 ms — 5.46 million allocations per second.

### Cost

Same probe program, same release profile, `main` in a temporary worktree against
this branch, three runs each (median), ns per call:

| Program | `main` | this branch | |
|---|---|---|---|
| non-leaking closure loop | 566 | 627 | +10.8 % |
| allocation-heavy literal loop | 800 | 903 | +12.9 % |
| the leaking loop | 579 | 881 | +52 % — but `main` reaches it by holding 143 MB of garbage; this branch with the collector switched off (`SF_GC_THRESHOLD=100000000`) takes **2 400 ns/call**, because of that garbage |

The plan's step 1 exit criterion is `≤ 2 %` on Speedometer. **It is not met and
not demonstrated**: `/tmp/speedo` is absent, so the Speedometer tests skip. The
honest statement is the table above and the reason it should shrink in step 2
(the per-node work goes away with bytecode) and step 3 (an allocation becomes a
pointer bump instead of four `Rc` words plus a registry entry).

## Knobs

| Variable | Effect |
|---|---|
| `SF_GC_THRESHOLD=<n>` | Pin the collection budget to `n` allocations instead of the adaptive `live containers` clamped to 10 000–100 000 |
| `SF_GC_STRESS=1` | Collect at every safepoint (slow; the correctness mode) |
| `SF_GC_STATS=1` | Print the counters on every pass |

## What still leaks

Ordered by how much they matter on a real page.

1. **A suspended generator.** `runtime/generator.rs` keeps each generator's state
   in a `STATES` map keyed by the object's `uid`, and the suspended continuation
   is a Rust closure (`Rc<dyn Fn>`). Both hold the frame strongly and neither is
   visible to the collector, so the frame stays a root and the generator object
   stays reachable from it: +34 MB over 20 000 iterations of
   `function make(){ function* g(){ yield 1; } const it = g(); it.next(); } make();`.
   Fixing it means giving the state a collector-visible edge and a finalizer —
   step 5's work.
2. **Native closures.** Anything reachable only through the captures of a
   `NativeFn` or an `Object::assign_hook` closure is a root. Converted DOM
   wrappers and host callbacks live here.
3. **Host tables.** `MODULE_CACHE`, the symbol registry, `MUTATION_OBSERVERS`,
   `WEAK` built-in storage, timer and listener registries are thread-locals and
   therefore roots. `MODULE_CACHE` keeps a module's namespace alive per URL.
4. **Per-interpreter built-ins.** Each `Interpreter` installs its own globals;
   a script that never lets go of one retains its cluster. On a page this is
   small, but a WPT harness that builds thousands of interpreters pays for it.
5. **Not incremental.** A pass walks the whole live set, so a page with a million
   live containers has a collection pause proportional to that. ADR 0042 step 4
   is where pauses come under a budget; until then the adaptive threshold is the
   only protection.
6. **`thrown_values`** (`Interpreter`) appends a `(message, Value)` per thrown
   exception and is only cleared per `run`; a long synchronous task that throws
   repeatedly retains those values.

## Reproducing

```sh
export CARGO_TARGET_DIR=/tmp/sf-target-runtime

# the measurement
cargo run --release -p swiftforge-js --example gc_probe -- leak 100000
cargo run --release -p swiftforge-js --example gc_probe -- control 100000
cargo run --release -p swiftforge-js --example gc_probe -- shapes 20000
cargo run --release -p swiftforge-js --example gc_probe -- sustained 20
cargo run --release -p swiftforge-js --example gc_probe -- watch 3600 /tmp/gc-watch.csv
# the long form of `watch` (an hour) samples every 10 s and exits non-zero on
# abnormal growth; it was run for 40 s here, which is what the table reports.

# the behaviour
cargo test -p swiftforge-js          # includes tests/gc.rs
SF_GC_STRESS=1 cargo test -p swiftforge-js
```

`watch` writes `t_s,rss_kb,delta_kb,calls,objects,functions,scopes,promises` and
fails (exit 1) when RSS grows more than 64 MB above the first post-warmup sample
or passes the renderer's 1 GiB cap.

## Plan and status

| Step | Deliverable | Status |
|---|---|---|
| 0 | Funnel, counters, probe, this matrix, ADR | **done** |
| 1 | Cycle collector (trial deletion), safepoints, adaptive budget | **done** (five of six shapes; generator states open) |
| 2 | Bytecode VM, explicit frames, AST evaluator kept as oracle | not started |
| 3 | Compact `Value`, `Heap`, `ObjId`, `Handle`, `RootSet`, tracing mark-sweep | not started |
| 4 | Generational + incremental, write barriers, p99 < 5 ms | not started |
| 5 | `WeakRef`, `FinalizationRegistry`, real `WeakMap`/`WeakSet`, host finalizers | not started |
| 6 | Baseline JIT, then an optimizing tier with deoptimization | not started |
| 7 | test262 and a WPT subset, score published | not started |
| 8 | Stress + poisoning + fuzzing, 0 use-after-free | stress mode only |
