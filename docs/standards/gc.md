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
| Visible roots at every safepoint: the global scope, `this`, module exports, the module cache, thrown values, `new_target`, the native `eval`, the inline cache — held in a `RootSet` and enumerated for a future marker | ✅ list only, no marker | `Interpreter::push_roots` in `runtime.rs`, `gc::RootSet::enumerate_roots` | `an_env_pushed_as_a_root_keeps_the_cycle_it_binds` and `a_safepoint_roots_the_interpreter_state_and_clears_it` (`gc.rs`); probe `SF_GC_ROOTS=1` |
| Adaptive allocation budget, `SF_GC_THRESHOLD`, `SF_GC_STRESS` | ✅ | `gc::threshold`, `gc::set_threshold`, `gc::set_stress` | probe `sustained`/`watch` vs pinned thresholds |
| Reclaimed containers have their slots cleared (`props`, `elements`, `proto`, `boxed`, `proxy`, scope bindings, promise reactions) | ✅ | `GcCell for Object`, `Scope` and `Promise` in `runtime/gc/nodes.rs` | the leak probe's flat RSS |
| Function tables (`FnEntry`) treated as edges of their function | ✅ | `runtime/proto.rs::push_fn_entry_values` | `class+method` and `class+static` shapes |
| Dead `Weak` handles pruned every 512 allocations: the handles added since the last tick, then a rotating sweep | ✅ | `Registry::prune_recent`, `prune_tail` | control probe: 432 KB instead of 7.4 MB; churn at 1 M live: **+5.0 MB** instead of **+1.13 GB** |
| **Bounded pass**: a candidate window, a bounded registry prune, a per-container edge cap | ✅ | `collect_inner`, `prune_window`, `MAX_EDGES_PER_NODE` | `gc_probe pause`: **0.8–1.0 ms** at 100 k, 300 k and 1 M live containers |
| `WeakRef`, `FinalizationRegistry`, `WeakMap`/`WeakSet` semantics (step 5) | ❌ | — | `WeakMap` entries are still strong; `js.md` row unchanged |
| Tracing heap, `ObjId`, `Handle`, `HandleScope`, `RootSet` (step 3) | ❌ | — | needs a traced frame from step 2; today the bytecode frame is a flat `Vec<Value>` |
| Generational / incremental marking, write barriers, p99 pause target (step 4) | ❌ | — | a pass is one stop-the-world window: bounded, but not preemptible |
| Bytecode VM (step 2) | ⚠️ | `runtime/bytecode/`: an AST → instruction compiler and a stack VM, all-or-nothing per program, with the tree walker as the oracle | `tests/bytecode.rs::the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus`, `an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker`; `run` takes the VM for any program the compiler accepts (`tests/bytecode.rs::run_takes_the_vm_for_a_program_in_the_subset`), and its slot frame is not a root set |
| JIT (step 6) | ❌ | — | needs the bytecode tier to cover calls and member access first |
| test262 harness (step 7) | ✅ | `scripts/run-test262.sh` + `examples/test262_run.rs`: every file of a checkout, one process each, the real harness includes, `$DONE`, module URLs, both strict modes, a dated score with its gaps | **12 706/53 998 (23.5 %)**, 2026-12-11, checkout `a0d14da6`, CI run on Linux, 32 `raw` counted apart, every file with a verdict; `js.md` has the failure split |
| WPT subset harness | ❌ | — | no suite is wired |

## How a pass works

1. **Candidates — a window, not the heap.** The thread-local registry holds one
   `Weak` per container. A pass prunes a bounded window of it, then takes the next
   window of at most `SF_GC_SLICE` candidates (20 000 by default) starting at a
   cursor that advances, so consecutive passes cover the whole heap in turn. It
   takes one strong reference per candidate so nothing else can free it mid-pass,
   and records each candidate's `Rc::strong_count` **before** its own reference
   exists. A full pass (`collect()`, i.e. an explicit `collect_garbage()`) takes
   the whole registry instead.
2. **Edges.** Every candidate's own slots are read: object `props`/`getters`/
   `elements`/`proto`/`boxed`/`proxy`; a function's `closure` plus the values in
   its `FnEntry` (prototype object, statics, accessors); a scope's bindings,
   `arguments` and parent; a promise's value, reactions and properties. A
   container with more than 16 384 slots contributes no edge at all (everything it
   points at stays rooted), so one huge array cannot make a pass unbounded.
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
5. **Prune.** A full pass prunes the registry; a bounded pass prunes as many
   entries as it examined. Either way the freed handles are dropped then, so the
   work stays proportional to the window. The periodic prune on the allocation
   path (every 512 allocations) is what keeps the registry free of shells
   between passes: it visits the handles added since the previous tick plus a
   rotating window sized by the backlog it is behind on (128 positions, up to
   4 096), so a steady churn costs about one `Weak::strong_count` per allocation
   and a mass drop is swept at a few handles per allocation. What that charges an
   allocation is measured in "What the window costs per allocation" below.

The pass can only be too conservative. It never subtracts a reference it did not
read out of a candidate's own slot, so live data cannot be freed by mistake — and
a candidate left outside the window is exactly that: a reference the pass did not
read, which keeps its target alive.

### What the window costs

A garbage cluster is reclaimed only by a pass that sees **all** of it: as long as
one container of the cluster is outside the window, that container's reference
into the window raises the count of every container it points at, and the pass
keeps them. Clusters of two or three containers — the leak shapes this work
started from — are collected by any window that contains them, and the cursor
makes sure the whole heap is covered. A cluster wider than one window is only
reclaimed by an explicit `collect_garbage()`, which walks everything and is
O(live); that is the deal the bounded pause buys, and it is pinned by
`tests/gc.rs::a_cluster_wider_than_the_window_is_only_reclaimed_by_a_full_pass`.

## Churn: does the prune keep up?

A dead handle is the only thing that keeps a container's memory reserved, so the
periodic prune has to clear shells at least as fast as the program makes them. A
fixed-rate rotating cursor cannot: at the first version of this prune it walked
1 024 entries per 4 096 allocations whatever the size of the registry, i.e. one
lap of a million handles every 4 million allocations, so the shells of a
churning heap piled up faster than the cursor reached them. Measured with
`gc_probe churn <live> <seconds>` (1 M containers retained, then a loop
that allocates and drops one object per iteration):

| Live containers | RSS above the live heap, churn | tracked handles at the end |
|---|---|---|
| 100 000 | +3.5 MB (24.8 M allocations) | 103 274 for 100 023 live |
| 300 000 | +4.9 MB (24.9 M allocations) | 303 887 for 300 023 live |
| 1 000 000 | **+8.2 MB** (37.2 M allocations) | 1 002 529 for 1 000 023 live |
| 1 000 000, fixed-rate prune (before) | **+1 133 MB** (34.7 M allocations) | 1 000 023 live, `reclaimed=0` |

The last row is the defect the measurement found: the registry held exactly the
live containers, the pass reclaimed nothing, and a gigabyte of RSS sat in dead
handles that the cursor had not reached yet. Visiting the tail — where the handles
of a churning heap are appended — costs one read per allocation and keeps the
shells within a few ticks. The rotating sweep still runs, small, for a container
that dies long after it was allocated. `tests/gc.rs::the_periodic_prune_keeps_up_with_a_churning_heap`
pins it: with the fixed-rate prune it fails at `891 428` handles for `100 208`
live objects.

```sh
cargo run --release -p swiftforge-js --example gc_probe -- churn 1000000 12
cargo run --release -p swiftforge-js --example gc_probe -- churn 100000 8
```

### Dropping everything at once

The churn case puts the shells at the tail, where the prune looks first. The
other case is the opposite: `live = null` on a million retained containers leaves
**only old handles**, which nothing but the rotating sweep will reach. Measured
with `gc_probe drop 1000000` (drops the set in one statement, then runs
allocations that keep nothing and reports the allocation index where the object
handles fall below 1 % of 1 000 022):

| Configuration | Handles gone at | RSS before → after the drop → settled |
|---|---|---|
| Rotating sweep alone (`SF_GC_THRESHOLD=1000000000`, no pass) | **80 000 allocations** | 805 → 821 → **790 MB** |
| Default policy | **60 000 allocations** | 806 → 822 → **791 MB** |
| `SF_GC_SLICE=5000` | 80 000 allocations | 805 → 821 → 790 MB |
| Same run with the fixed-rate window (before) | 4 660 000 / 7 960 000 allocations | 806 → 822 → 792 MB |
| 300 000 containers, default policy | 20 000 allocations | 244 → 251 → 252 MB |

A million dropped handles take **60 000 allocations** instead of 4.66 M under
the default policy, and 80 000 instead of 7.96 M with the passes pinned off —
78 and 100 times fewer — because the rotating window is sized by the backlog it
is behind on: `tracked × dead_fraction / 4` handles per tick, floored at 128 and
capped at 4 096, on a tick every 512 allocations. The dead fraction comes from
the previous window itself (removed / visited), so the sweep accelerates on its
own when a mass drop fills the registry with shells and drops back to its floor
as soon as the windows stop finding dead handles. The budget is also shared by
vector size: an equal quarter per vector spent three quarters of the window on
the functions, scopes and promises a program barely fills.

The tick frequency is what makes the small cap affordable. The sweep budget is
per tick, so at the cap the sweep spends 4 096 positions per 512 allocations — 8
per allocation, eight times the 1-per-allocation rate of the 4 096 tick — while
the tick itself stays at ~0.1 ms. The tail batch is what used to floor it: 4 096
new handles paid in one allocation cost 0.12–0.14 ms on its own.

This is what makes the tail of a mass drop cheap — 300 000 containers clear in
20 000 allocations — but it is still a tail: the `Rc` boxes are held until the
sweep reaches them, and a heap that drops its whole set and then stops allocating
altogether (no ticks, no passes) keeps the shells until it allocates again. That
is the documented cost of a prune that keeps up with steady churn without walking
the heap; a generational scheme (ADR 0042 step 4) is what would make a mass drop
free.

The RSS column is its own finding: it does **not** come back. Dropping the set
frees its contents (−13 MB: 822 → 791 MB is the 1.5 % a million empty objects
hold), and pruning the handles frees the `Rc` boxes — `gc_stats()` ends at
`objects=21`, so the memory really is released — but the allocator keeps the pages
on this platform. A page that drops a large object graph therefore does not see
its RSS fall; what it gets back is reusable heap, and only after the sweep has
walked the drop — 80 000 allocations for a million containers, 20 000 for
300 000.

```sh
cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
SF_GC_THRESHOLD=1000000000 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
SF_GC_SLICE=5000 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
```

### What the window costs per allocation

The window runs inside an allocation, so what it charges one allocation is the
number that matters, not the total. `gc_probe drop` times every 20 000-iteration
batch and reads the prune's own counters (`gc::prune_stats()`) between batches:
positions visited, time spent, the longest single tick. With the passes pinned
off (`SF_GC_THRESHOLD=1000000000`) the sweep is the only thing clearing shells:

| Phase | Containers allocated | ns per container, whole batch | of which prune | prune share | Mean tick | Longest tick |
|---|---|---|---|---|---|---|
| Sweep, 4 096 tick (before) | 1 040 026 | 171 | 33.4 | 19.5 % | 137 µs | 151 µs (plus the one-off below) |
| Stable after it | 8 000 200 | 146 | 8.4 | 5.7 % | 37 µs | 140 µs |
| Sweep, 512 tick (now) | 160 004 | 333 | 188.3 | 56.5 % | 96 µs | 140 µs (plus the one-off below) |
| Stable after it | 8 000 200 | 145 | 7.7 | 5.3 % | 3.9 µs | 48–62 µs |

The probe's `allocations` counter is nominal (20 000 per batch, one per loop
iteration); an iteration allocates two containers — the object and a scope — so
the throughput columns count containers with `gc::allocated()`. The prune's share
per container rose during recovery (33 → 188 ns) because the same million
positions now land in 160 004 allocations instead of 1 040 026: the recovery is
6.5× shorter, so each allocation carries more of it. What matters is where it
lands: the sweep phase takes 53 ms instead of 178 (64 ms at the old 16 384 cap),
and the stable phase did not move — 7.7 ns per container against 8.4, 5.3 % of an
allocation, and a mean tick of 3.9 µs.

#### The tail batch was the floor

Every tick visits the handles added since the previous one, and at a
4 096-allocation tick that batch alone took 0.12–0.14 ms — above the ~0.1 ms
budget whatever the sweep cap did, because it is paid in one allocation. The tick
now runs every 512 allocations, so the tail batch is at most 512 handles; the
sweep floor fell from 1 024 to 128 to keep it at a quarter position per
allocation. `PRUNE_EVERY` moves both numbers; the cap still bounds the sweep.

| `PRUNE_EVERY` | Tail batch | Allocations to clear 1 M | Sweep mean tick | Longest stable tick | Sweep phase wall time |
|---|---|---|---|---|---|
| 4 096 (before) | 4 096 | 520 000 | 137 µs | 140 µs | 178 ms |
| 1 024 | 1 024 | 140 000 | 76 µs | 55 µs | 59 ms |
| **512 (now)** | **512** | **80 000** | **96 µs** | **62 µs** | **53 ms** |

A shorter tick is not paid for in allocations — the opposite. The sweep budget is
per tick, so a tick every 512 allocations gives 8 sweep positions per allocation
at the cap, eight times the previous rate, and the million clears in 80 000
allocations under the pinned policy instead of 520 000, 60 000 instead of 440 000
under the default one. The stable phase pays the same prune per allocation as
before (7.7 ns against 8.4): the tail visits one handle per allocation whichever
batch pays it, and the sweep floor is scaled with the tick.

The cap still bounds the sweep, `SF_GC_SWEEP=<n>` (tick 512, passes pinned off):

| Cap | Allocations to clear 1 M | Sweep mean tick | Longest stable tick | Sweep phase wall time |
|---|---|---|---|---|
| 8 192 | 40 000 | 185 µs | 752 µs (one outlier) | 40 ms |
| **4 096 (now)** | **80 000** | **96 µs** | **48–62 µs** | **53 ms** |
| 3 072 | 100 000 | 78 µs | 28–53 µs | 58 ms |
| 2 048 | 140 000 | 47 µs | 50 µs | 64 ms |

Sweep phase wall time is the mean ns per container times the containers, i.e.
what the churn-rate allocation spends before the shells are gone. The cap still
trades latency for allocations: 4 096 is the knee for the ~0.1 ms target, 2 048
costs 47 µs but 140 000 allocations, and 8 192 clears in 40 000 with a mean tick
of 185 µs. The bound is pinned rather than observed:
`tests/gc.rs::the_prune_tick_never_visits_more_than_its_ceiling` asserts that
after a mass drop no tick exceeds `gc::tick_ceiling()` — the sweep ceiling, the
512 tail handles and the per-vector minimum's three extra positions.

#### The one-off tick is the allocator

A tick has two halves, and `SF_GC_STATS=1` times them apart: it holds the removed
handles until the end of the tick and releases them in one go
(`Registry::flush_spares`), so `gc::prune_stats()` reports the walk and the
release of the longest tick separately. The deferral touches each `Rc` box twice
and costs 1–2 ns per released handle, so the default path releases each handle
where it finds it; the probe prints zeros for the split unless it runs with
`SF_GC_STATS=1`.

On the 1 M drop the longest tick is **10 035 µs = 57.3 µs of walk + 10 009.5 µs
of release**. 99.8 % of the spike is the allocator freeing the `Rc` boxes; no
run's walk went above 120 µs, and the other 312 ticks of the same run release
their 4 096 handles in tens of microseconds, so the spike is not proportional to
what the tick frees.

It follows the volume freed, not the window or the heap:

| Dropped containers | Longest tick | of which release |
|---|---|---|
| 300 000 (two runs) | 102 / 156 µs | 77 / 122 µs |
| 600 000 | 4 749 µs | 4 725 µs |
| 1 000 000 | 8 944–10 035 µs | 8 543–10 010 µs |

and it needs the mass drop rather than a big heap: `churn 1000000 6` runs 38 967
ticks on a million live containers with a longest tick of 67 µs. The same one-off
lands in a `collect_slice` pass when the drop is drained by passes instead of the
sweep — the longest of the 48 passes is 7.8 ms, at the pass that takes the
cumulative count of released handles past ~320 000, where the RSS drops 821 →
790 MB — so who frees the box does not matter, how much has been freed does. It
is also independent of the window (the same 7–10 ms at caps 1 024–16 384 and
ticks 512–4 096) and of `MallocNanoZone` and `MallocScribble`:

| Setting | Longest sweep tick | of which release |
|---|---|---|
| default | 10 035 µs | 10 010 µs |
| `MallocNanoZone=0` | 9 206 µs | 9 182 µs |
| `MallocScribble=1` | 8 541 µs | 8 516 µs |
| `MallocSpaceEfficient=1` | 4 445 µs | 4 370 µs |
| **`MallocLargeCache=0`** | **259 µs** | **221 µs** |

That identifies it: macOS libmalloc returning memory it had cached from the freed
boxes, once about 320 000 of them (~30 MB) have come back. It cannot be removed
from inside the registry — the handle has to be released for the container's
memory to come back, the release is the work, and the cost lands once, at that
volume, whatever batches the release is split into. What it can be is
circumscribed from outside the engine: a host that sets `MallocLargeCache=0` in
its process removes it (and the stable-phase outliers — 721 µs and 293 µs in two
of these runs — with it) at no measurable throughput cost, `churn 1000000 6`
doing 17.98 M allocations with the cache and 17.78 M without, inside run-to-run
noise.

#### Another allocator removes it, and is faster

The probe can be linked against mimalloc (`--features mimalloc` puts a
`#[global_allocator] static ALLOC: mimalloc::MiMalloc` in the example; the engine
keeps no allocator of its own), and the event disappears outright:

| 1 M drop, then 1 M live churn | libmalloc | mimalloc |
|---|---|---|
| longest sweep tick | 8 898–10 035 µs | **152 µs** |
| of which release | 8 874–10 010 µs | 76 µs |
| longest `collect_slice` pass (drain) | 7 800 µs | **500 µs** |
| RSS after the drop | 821 MB, 790 MB after the release | 804 MB, flat |
| drop phase, ns per allocation | 356 | 172 |
| `churn 1000000 6`: allocations | 18.16 M | **23.88 M** (+31 %) |
| `churn 1000000 6`: mean / longest tick | 5.2 / 88 µs | 2.2 / 109 µs |

The gain holds over minutes, on the two long scenarios — `sustained`, the leak
program at full speed, and `watch`, which fails if the RSS grows 64 MB over its
first sample:

| Run | libmalloc | mimalloc |
|---|---|---|
| `sustained 90`: calls | 85.29 M | 99.41 M (+16.6 %) |
| `sustained 90`: RSS | 7 168 KB | 7 840 KB |
| `watch 90`: calls | 98.20 M | 118.00 M (+20.2 %) |
| `watch 90`: RSS, worst / last delta | 2 544 / 1 792 KB | 3 072 / 1 728 KB |
| `watch 180`: calls | 193.79 M | 226.92 M (+17.1 %) |
| `watch 180`: RSS, worst / last delta | 2 560 / 2 416 KB | 3 120 / 3 088 KB |
| `watch 180`: result | ok | ok |
| `watch 180`: longest pass | 2.54 ms | 5.70 ms |

Both heaps stay flat while 580 M and 680 M containers are reclaimed, so the
leak's containers go in both cases and the throughput ratio is the one the churn
showed. The one number that goes the other way is the longest collection pass:
2.5–2.9 ms against 5.7 ms, and 11.1 ms once in the 90 s run. The 11.1 ms turned
out to be the host, not the collector ("The multi-millisecond pass is the
host"); its RSS also sits ~0.6 MB above libmalloc's at the same point, which is
allocator overhead rather than growth.

So the ~10 ms is not the registry's work by any reading, and the engine does not
have to live with it: a host that links mimalloc as its global allocator gets the
release spread over its own batches, 17–31 % more allocation throughput on the
same programs, and never holds the 31 MB libmalloc parks behind its cache. The cost is
one optional dependency in the probe build, not in the engine's default graph
(`swiftforge-js`'s `mimalloc` feature). A slab or pooled `Rc` box (ADR 0042 step
3's heap) would remove the allocation itself, and is the fix that does not depend
on the host choosing an allocator. Until one of the two is in place the number is
published rather than claimed away: one ~10 ms release per million-handle mass
drop under libmalloc, while the registry's own tick stays under 120 µs and
`gc::tick_ceiling()` still bounds what it visits.

```sh
SF_GC_THRESHOLD=1000000000 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
SF_GC_THRESHOLD=1000000000 SF_GC_SWEEP=8192 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
SF_GC_THRESHOLD=1000000000 SF_GC_SWEEP=2048 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
# split the longest tick into its walk and its release
SF_GC_STATS=1 SF_GC_THRESHOLD=1000000000 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
MallocLargeCache=0 SF_GC_STATS=1 SF_GC_THRESHOLD=1000000000 cargo run --release -p swiftforge-js --example gc_probe -- drop 1000000
# the same drop drained by bounded passes, and the same run under mimalloc
SF_GC_THRESHOLD=1000000000 cargo run --release -p swiftforge-js --example gc_probe -- drain 1000000
cargo run --release -p swiftforge-js --example gc_probe --features mimalloc -- drop 1000000
cargo run --release -p swiftforge-js --example gc_probe --features mimalloc -- churn 1000000 6
cargo run --release -p swiftforge-js --example gc_probe --features mimalloc -- watch 180 /tmp/gc-watch.csv
# every pass over 2 ms, with its phase split and (macOS) its CPU time
SF_GC_PASS_LOG=2 cargo run --release -p swiftforge-js --example gc_probe --features mimalloc -- watch 90 /tmp/gc-watch.csv
# allocation calls per pass, counted by a pass-through global allocator
SF_GC_PASS_LOG=0.05 cargo run --release -p swiftforge-js --example gc_probe --features count-alloc -- leak 100000
```

### The multi-millisecond pass is the host

`pass_ms_max` cannot tell a pass that worked from a thread the OS did not run.
`SF_GC_PASS_LOG=<ms>` prints every pass over the threshold with its phase split
(snapshot, edges, mark, sweep, release, finish) and, on macOS, the thread's CPU
time for it: the two clocks together say which one it was. `watch`, same 5 211
candidates and 5 001 containers reclaimed per pass:

| Run (90 s) | passes ≥ 2 ms | worst wall | worst CPU |
|---|---|---|---|
| mimalloc, machine busy | 37 / 40 / 37 | 7.46 ms | not measured |
| libmalloc, machine busy | 65 | 8.39 ms | not measured |
| mimalloc, machine quiet | 3 | 2.15 ms | 2.03 ms |
| libmalloc, machine quiet | 24 | 42.30 ms | 3.55 ms |

Over 120 s with the log at 1 ms: mimalloc 156 passes ≥ 1 ms (38 of them ≥ 2 ms),
worst wall 5.25 ms for 2.17 ms of CPU, worst CPU 2.83 ms; libmalloc 287 (79 at
≥ 2 ms), worst wall 7.43 ms for 1.80 ms of CPU, worst CPU 4.64 ms.

The 11.10 ms never came back: its run had a compile and two shells on the same
machine, and the same binary prints 37–40 passes over 2 ms while busy against 3
while quiet. The giveaway is the 42.30 ms pass — 1.00 ms of CPU and 41 ms of wall
is a thread that was not scheduled, and no allocator choice buys that back. What
the collector itself spends, frees included, tops out at 2.83 ms under mimalloc
and 4.64 ms under libmalloc, against the 0.4–0.5 ms of a typical pass. The frame
budget at 60 fps is 16.7 ms, so 2.8 ms fits, and so would have the 11 ms; it
would not fit a 120 Hz frame (8.3 ms), which is the reason to keep the outlier
out of the collector rather than to accept it. The phases also named the lever:
`edges` allocated one `Vec` per candidate (8 490 allocation calls a pass, counted
rather than guessed — see "Flat edges (CSR)"), and `sweep`/`release` free the
5 001 containers the pass reclaimed.

### Flat edges (CSR), and the buffer behind them

`edges` used to allocate a scratch `Vec` per candidate and then a filtered copy,
and `proto::fn_entry_values` allocated a `Vec<Value>` per Function candidate.
`--features count-alloc` (a pass-through global allocator in the crate, off by
default) counts both: the `SF_GC_PASS_LOG` line carries the pass's `allocs=`. `leak 100 000` at the default threshold, 60 passes, 5 211 candidates and
5 001 reclaimed per pass, three builds of the same probe:

| | `Vec` per candidate | CSR | CSR + caller buffer |
|---|---|---|---|
| allocation calls per pass | 8 490 | 1 731 | **36** |
| of which `fn_entry_values` | — | 1 695 | 0 |
| pass, median of 60 | 0.49 ms | 0.42 ms | **0.37 ms** |
| `edges` phase, median of 60 | 0.26 ms | 0.21 ms | **0.16 ms** |
| `watch 90`, calls, mimalloc | 122.25 M | 126.03 M | **135.85 M** |
| `watch 90`, calls, libmalloc | 97.83 M | 104.27 M | **114.53 M** |
| 300 s `watch`, p50 / p99 / p99.9, mimalloc | 0.35 / 0.50 / 1.47 ms | 0.32 / 0.34 / 0.55 ms | 0.32 / 0.54 / 1.39 ms |
| the same three, spread over its 3 sessions | 0.35–0.36 / 0.38–0.69 / 1.36–1.88 | 0.31–0.33 / 0.34–0.74 / 0.48–2.11 | 0.32–0.34 / 0.42–0.63 / 1.33–1.73 |
| 300 s `watch`, p50 / p99 / p99.9, libmalloc | 0.51 / 0.77 / 2.25 ms | 0.39 / 0.64 / 1.73 ms | 0.39 / 0.70 / 1.82 ms |
| the same three, spread over its 3 sessions | 0.49–0.51 / 0.58–1.27 / 1.37–2.83 | 0.39 / 0.42–0.65 / 0.73–2.00 | 0.36–0.40 / 0.41–0.72 / 0.79–1.85 |

The 1 695 is measured, not read off the source: leaving the pass untouched and
skipping that one call takes the count from 1 731 to 36, which is what a pass
still allocates — its five vectors growing. The edges are one flat buffer in CSR
order plus an offsets array, with the scratch and the value buffer reused across
candidates.

What the two changes buy is visible in the pass itself: 8 490 allocation calls
become 36, the typical pass 0.49 ms becomes 0.37 ms, and its `edges` phase 0.26 ms
becomes 0.16 ms. Across 90 s `watch` runs the same binary does 10–16 % more calls
end to end.

The four percentile rows are medians of three sessions per build and allocator —
eighteen 300 s runs in all, 3.9 M passes — and the row under each pair is how far
its three sessions went. Only p50 survives that repetition: 0.35 / 0.32 / 0.32 ms
under mimalloc and 0.51 / 0.39 / 0.39 ms under libmalloc, each build's three
sessions inside 0.02 ms of one another, CPU time agreeing with wall. p99 already
moves with the host: the CSR build alone gives 0.34, 0.34 and 0.74 ms under
mimalloc, a wider spread inside one build than the 0.20 ms that separates it from
`Vec`. p99.9 ranks nothing — 0.48 to 2.11 ms for CSR against 1.33 to 1.73 for the
final build under mimalloc, ranges that overlap end to end — and the counts of
passes over 1 ms of wall say the same, 110 to 3 195 across the eighteen runs, 110
to 1 167 for a single binary. In the body the edges are the whole gain: p50 0.35 →
0.32 ms under mimalloc and 0.51 → 0.39 under libmalloc. The caller buffer moves
allocation calls 1 731 → 36 and leaves p50 where it was, 0.32 / 0.39, so nothing
in the table separates the last two builds, and nothing past p99 is a signal.

### Percentiles, not the maximum of one run

A single maximum on a shared machine says more about the host than about the
collector. The CSR table above gives p50 / p99 / p99.9 as medians over three
sessions per build; this is the final build's own three, same protocol, every
pass logged, 5 211 candidates and 5 001 reclaimed per pass:

| final build, 300 s `watch` | passes | p50 | p90 | p99 | p99.9 | p99.99 | max wall | max CPU | over 1 ms |
|---|---|---|---|---|---|---|---|---|---|
| mimalloc, session 1 | 243 105 | 0.32 | 0.33 | 0.42 | 1.33 | 3.06 | 6.40 ms | 3.04 | 439 |
| mimalloc, session 2 | 234 018 | 0.32 | 0.38 | 0.54 | 1.39 | 3.56 | 13.38 ms | 3.15 | 368 |
| mimalloc, session 3 | 227 379 | 0.34 | 0.39 | 0.63 | 1.73 | 3.46 | 10.42 ms | 3.05 | 446 |
| libmalloc, session 1 | 205 712 | 0.36 | 0.37 | 0.41 | 0.79 | 2.22 | 12.01 ms | 3.07 | 145 |
| libmalloc, session 2 | 196 354 | 0.39 | 0.48 | 0.72 | 1.82 | 4.04 | 16.66 ms | 3.18 | 689 |
| libmalloc, session 3 | 198 808 | 0.40 | 0.45 | 0.70 | 1.85 | 3.51 | 4.53 ms | 2.79 | 358 |

The tail is not the collector growing. The wall maximum of one binary spans 6.40
to 13.38 ms over its three sessions while its worst CPU pass stays between 3.04
and 3.15 ms: the millisecond tail is time spent off the CPU, not a pass that took
longer. The counts over 1 ms of wall go 439 / 368 / 446 under mimalloc and
145 / 689 / 358 under libmalloc for the same code, a factor of three between
sessions. In an earlier session this same build had 8 passes in 257 839 that lost
more than 1 ms to not being scheduled; the 11 ms story of the section above is
that tail seen once. What holds across all three sessions is the body — 0.32 to
0.40 ms at p50 — and nothing past p99.

### In the app binary

Production pages run in the bundled `swiftforge-renderer` child — `sf_page_create`
always spawns one unless a debug shell allows `SF_RENDERER=in-process` — so that
is where the allocator has to be chosen, not the shell's `swiftforge-ffi`
staticlib. The switch is a `mimalloc` feature on `swiftforge-renderer` (optional
dependency, `#[global_allocator]` in its `main.rs`, off by default), enabled
where the binary is built:

```sh
cargo build --release -p swiftforge-renderer --features mimalloc --target aarch64-apple-darwin
```

That crate and `scripts/build-app.sh` belong to the renderer's owner, so the
change is requested in `docs/handoff/README.md` rather than applied from this
chantier. The engine keeps its allocator-free default: `swiftforge-js`'s `mimalloc` feature is
opt-in and only the probe turns it on.

## Pause

What one pass costs while `N` containers stay alive and the heap keeps
allocating. `gc_probe pause <live>` builds `live` objects retained in a global
array, pins the allocation budget so passes fire during a further 5 000
allocating calls (that is the `max_pass_ms` column), then times one explicit full
pass. Same process, release, 2026-12-07.

| Live containers | max pass, no bound (`SF_GC_SLICE=100000000`) | max pass, slice 20 000 (default) | max pass, slice 5 000 |
|---|---|---|---|
| 100 000 | 6.43 ms | **0.78 ms** | 0.22 ms |
| 300 000 | 17.24 ms | **1.02 ms** | 0.28 ms |
| 1 000 000 | 59.71 ms | **0.94 ms** | 0.27 ms |

The bounded column is flat: the pause follows the slice, not the size of the heap
(13 to 63 times shorter at 1 M). Before the bound, a pass at 1 M live containers
was 57–69 ms, i.e. four dropped frames at 60 fps; the frame budget is 16.7 ms.
The explicit full pass still costs what it costs — 6.4 / 17.2 / 60 ms for
1e5 / 3e5 / 1e6 live containers — and that is the point: the host asks for it.
On the leak workload the same counters read `pass_ms_last=0.52 pass_ms_max=1.12`
over 100 000 calls, and a 30 s sampled run reports `pass_ms_max=4.76` over
31.5 million calls with fewer than 2 000 live containers (the outliers are one
process being descheduled, not a bigger pass).

```sh
cargo run --release -p swiftforge-js --example gc_probe -- pause 100000
cargo run --release -p swiftforge-js --example gc_probe -- pause 1000000
SF_GC_SLICE=5000 cargo run --release -p swiftforge-js --example gc_probe -- pause 1000000
SF_GC_SLICE=100000000 cargo run --release -p swiftforge-js --example gc_probe -- pause 1000000
```

## Measurements

`examples/gc_probe.rs`, all numbers from one process each.

| Run | Command | Result |
|---|---|---|
| Leak, before this work (`e94b7ed`) | `gc_probe leak 100000` | **+142 864 KB** (139.5 MiB), **1 463 B/call** |
| Leak, now | `gc_probe leak 100000` | **+2 128 KB (2.1 MB)**, **21 B/call**, flat after 25 000 calls |
| Witness, before | `gc_probe control 100000` | +48 KB |
| Witness, now | `gc_probe control 100000` | **+432 KB**, `reclaimed=0` — the collector has nothing to reclaim |
| Sustained 20 s | `gc_probe sustained 20` | 19 471 192 calls, **+2 736 KB**, 11 681 passes, 58 416 573 containers reclaimed, `pass_ms_max=4.62` |
| Sampled 30 s | `gc_probe watch 30 /tmp/gc-watch.csv` | RSS **7 344 KB flat** for the whole run, 31 527 420 calls, `pass_ms_max=4.76`, `result=ok` |
| Shape: block | `gc_probe shapes 20000` | 829 → **207 containers** after a pass |
| Shape: `class` + method | same | 707 → **207** |
| Shape: `class` + static only | same | 707 → **207** |
| Shape: object literal capturing the function | same | 603 → **207** |
| Shape: `for..of` binding | same | 1 427 → **207** |
| Shape: suspended generator | same | 80 612 → **80 612** — **still leaks**, see below |

The final leak run's own counters: `objects=1037 functions=1201 scopes=1017
promises=0 live_bytes=484552 alloc=606211 collections=60 reclaimed=299952
examined=5213 pass_ms_last=0.52 pass_ms_max=1.12`, in 109 ms — 5.5 million
allocations per second.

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
| `SF_GC_SLICE=<n>` | Candidates one pass may examine (default 20 000). This is the pause knob: the table above is 0.8–1.0 ms at 20 000 and 0.2–0.3 ms at 5 000, whatever the size of the heap |
| `SF_GC_STATS=1` | Print the counters on every pass |
| `SF_GC_ROOTS=1` | Print the rooted containers at every safepoint (`scopes=`, `values=`, `containers=`) |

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
5. **Bounded, not incremental.** A pass examines a window (`SF_GC_SLICE`) and is
   not preemptible: it stops the world for ~1 ms at the default slice, whatever
   the heap, and the same for a bounded prune. What it buys that with is
   coverage: a garbage cluster wider than one window waits for an explicit
   `collect_garbage()`, which is O(live) (60 ms at 1 M live containers). ADR 0042
   step 4 (incremental marking with write barriers) is what removes the window.
6. **A mass drop pays in allocations, not in RSS.** The periodic prune clears
   fresh shells at the rate they are created, and a workload that drops a large
   retained set in one statement waits for the rotating sweep — 60 000
   allocations for 1 M handles, ~0.05 s of churn-rate allocation, because the
   window grows with the backlog (capped at 4 096 positions per tick, a tick
   every 512 allocations, ~0.1 ms). What it cannot do is give the RSS back: the boxes are released to the allocator,
   which keeps the pages. Measured in “Dropping everything at once” above.
7. **`thrown_values`** (`Interpreter`) appends a `(message, Value)` per thrown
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
| 2 | Bytecode VM, explicit frames, AST evaluator kept as oracle | **partial** — compiler + stack VM for the pure subset, oracle tests green; the frame is a flat slot `Vec<Value>`, not an explicit traced frame, and `run` still uses the tree walker |
| 3 | Compact `Value`, `Heap`, `ObjId`, `Handle`, `RootSet`, tracing mark-sweep | not started |
| 4 | Generational + incremental, write barriers, p99 < 5 ms | not started (the window keeps a pass at ~1 ms, bounded but not preemptible) |
| 5 | `WeakRef`, `FinalizationRegistry`, real `WeakMap`/`WeakSet`, host finalizers | not started |
| 6 | Baseline JIT, then an optimizing tier with deoptimization | not started |
| 7 | test262 and a WPT subset, score published | **partial** — test262 published: **12 706/53 998 (23.5 %)**, 2026-12-11, every file counted; no WPT harness |
| 8 | Stress + poisoning + fuzzing, 0 use-after-free | stress mode only |
