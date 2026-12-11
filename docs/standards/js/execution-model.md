# JavaScript — execution model

See `../js.md` for the legend (✅, ⚠️, ❌), the test
locations and the crate split. Update this file with the code.

- Single-threaded; timers use a virtual clock that advances with rAF frames
  (`timers.rs` adds 16 ms per frame; covered by
  `primitives.rs::raf_runs_with_controllable_clock`) and drains after the
  initial script. `performance.now()` is real wall-clock time.
- `await` on a pending promise pumps timers/rAF/microtasks until settlement
  (`primitives.rs::await_pumps_raf_to_settlement`).
- **Reference counting plus a cycle collector** (steps 0 and 1 of
  `docs/decisions/0042-garbage-collection.md`; the matrix is
  `docs/standards/gc.md`). Values are still `Rc`-shared and there is no heap and
  no tracing collector, but every object, function, scope and promise the
  interpreter allocates goes through `runtime/gc.rs`, which registers a `Weak`
  handle and keeps exact counters, and a trial-deletion pass reclaims the cycles
  reference counting cannot: a candidate's `Rc::strong_count` minus the references
  it holds to other candidates is its external count, everything reachable from a
  candidate with an external reference is live, and the rest is garbage whose
  slots are cleared. Passes run at safepoints — a returning user call, the end of
  a microtask drain, the end of a run — when the allocation budget is spent, never
  on every call. The budget is adaptive (the live container count, clamped to
  10 000–100 000 allocations); a pass examines a bounded window of at most
  `SF_GC_SLICE` candidates (20 000 by default) and prunes a bounded window of the
  registry, so its cost follows the window and not the heap: **0.8–1.0 ms** at
  100 000, 300 000 and 1 000 000 live containers (0.2–0.3 ms at `SF_GC_SLICE=5000`),
  against 6 / 17 / 60 ms for a pass over the whole heap; a garbage cluster wider
  than one window is only reclaimed by an explicit `collect_garbage()`, which is
  O(live). A million live containers under allocation churn hold their RSS to
  **+8.2 MB** above the live heap (`gc_probe churn 1000000 12`), and the dead
  handles the registry keeps between prunes stay within a few thousand. Dropping a
  large retained set is the inverse case: 1 M containers dropped in one statement
  leave their `Rc` boxes to the rotating sweep, which sizes its window by the
  backlog it observed (60 000 allocations for the million, 78 times fewer than a
  fixed rate, with the sweep capped at 4 096 positions and ticked every 512
  allocations so its mean cost is ~0.1 ms; the stable prune is 7.7 ns per
  container allocated), and RSS does not fall afterwards (the allocator keeps the pages) —
  the memory is released, but the heap only becomes reusable, not smaller. `SF_GC_THRESHOLD` pins the budget, `SF_GC_STRESS=1`
  collects at every safepoint, `SF_GC_STATS=1` prints the counters, and
  `Interpreter::collect_garbage()`/`gc_stats()` expose both to a host.
  Measured with `examples/gc_probe.rs`, release, one interpreter (2026-12-07):
  100 000 calls of `function make(){ function C(){} C.prototype.marker = 1; } make();`
  grow RSS by **2 128 KB (2.1 MB, 21 bytes per call)** against **142 864 KB
  (1 463 bytes per call)** before, and the growth is flat after 25 000 calls; the
  witness with the cycle broken by hand grows **432 KB** and a pass reclaims
  **0** containers on it. A 20 s sustained run (19.47 million calls) grows
  **2 736 KB**; a 30 s sampled run holds RSS at **7 344 KB** over 31.5 million
  calls. The six shapes: a declaration in a block, `class` + method, `class` +
  static only, an object literal that captures the function, and a `for..of`
  binding all return to the interpreter's baseline (207 containers after 20 000
  iterations, from 600–1 400 mid-run); a **suspended generator still leaks**
  (+34 MB over 20 000 iterations), because its suspended continuation is a Rust
  closure and its state a `uid`-keyed thread-local, neither visible to the
  collector. Cost: +10.8 % on a non-leaking closure loop (566 → 627 ns per call)
  and +12.9 % on an allocation-heavy literal loop (800 → 903 ns) against `main`
  in the same release profile; the leaking loop costs 881 ns per call here against
  **2 400 ns** with the collector switched off (its 143 MB of garbage is what
  takes the time) and 579 ns on `main`, which leaks. Speedometer was **not run**
  (its mirror is absent, so the tests skip), so the plan's `≤ 2 %` regression
  budget is **not demonstrated**. Still open: no `WeakRef`/`FinalizationRegistry`
  and `WeakMap`/`WeakSet` entries are still strong (step 5); the bytecode tier's
  frame is a flat `Vec<Value>`, not a traced root set, so a tracing collector is
  still out of reach (steps 2–3); the pass is not incremental —
  bounded, but it stops the world for its window; suspended generators, native closure captures and
  the thread-local host tables (`MODULE_CACHE`, symbol registry, observers,
  listeners, timers) are roots; `thrown_values` keeps one entry per throw until
  the next `run`.
- **Bytecode tier: partial, and `run`'s path for the programs it accepts** (ADR
  0043; ADR 0050 step 1). The compiler in
  `runtime/bytecode/` turns a program into a linear instruction stream with an
  operand stack, which `Interpreter::run_bytecode` executes. It covers the
  computational subset: number/string/boolean/`null`/`undefined` literals,
  declared slots and global reads, unary operators except `delete`, binary
  operators except `in`/`instanceof`, `&&`/`||`/`??`, the conditional and comma
  operators, `=` (on a binding or a member) and the arithmetic compound
  assignments on a binding, `var`/`let`/`const`, `if`, `while`, `do-while`,
  `for` (the parser's desugaring), blocks, unlabeled `break`/`continue`, member
  reads (`a.b`, `a[k]`), calls (`f(x)` and `a.b(x)`) and a top-level function
  declaration. A call is not a second evaluator: the callee runs on the tree
  walker — a method call takes the same three steps the walker takes, in the
  same order (the host's own method, then the member lookup, then the call with
  the receiver as `this`) — and a top-level `function f(){}` is instantiated by
  the walker's own hoist into the global scope, so a call above the declaration
  sees the same function object. Compilation is **all-or-nothing**: a literal
  object/array, `new`, `++`, `try`, `switch`, a label,
  `for..in`/`for..of`, `with`, a module, a generator, `await` or `yield`
  anywhere, a function declaration below the top level, a method call named
  `dispatchEvent`/`click`/`attachShadow` (the walker special-cases those on a
  host node before any lookup), or a program with a function whose `let`/`const`
  sits inside a block (that binding needs its own scope, which one flat frame
  does not give) keeps the whole program on the tree walker, so no program is
  ever half-run by one engine and half by the other. Operators, name lookup and
  error text are the walker's own helpers (`add_values`, `binary_values`,
  `eval_ident`, `to_number_primitive`, `get_member`, `set_member`, `call`,
  `call_with_this`), so the two agree by construction:
  `tests/bytecode.rs::the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus`
  runs 31 programs through both engines and pins each expected answer, so a
  corpus both engines answer `undefined` cannot look like agreement;
  `tests/bytecode.rs::a_loop_that_calls_a_function_agrees_with_the_tree_walker` and
  `tests/bytecode.rs::a_method_call_sees_its_receiver_as_this` pin the call shapes;
  `tests/bytecode.rs::an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker` shows a
  missing global reports the same `ReferenceError`, offset included;
  `tests/bytecode.rs::a_nested_block_scope_keeps_the_program_on_the_tree_walker` and
  `tests/bytecode.rs::an_unsupported_construct_keeps_the_whole_program_on_the_tree_walker` pin the
  refusal rule. **`Interpreter::run_program` now runs the VM whenever
  `compile` accepts the program, and the tree walker otherwise** (2026-12-10).
  Evidence: `tests/bytecode.rs::run_takes_the_vm_for_a_program_in_the_subset`
  pins the path with the `vm_runs` counter, `tests/bytecode.rs::a_program_outside_the_subset_stays_on_the_tree_walker`
  pins the refusal, the whole `swiftforge-js`, `swiftforge-webapi` and
  `swiftforge-page` suites pass, and the verdicts of
  `TodoMVC-JavaScript-ES5`, `TodoMVC-jQuery` and `TodoMVC-Lit-Complex-DOM` are
  unchanged (OK, 3/3 each). The executor keeps **explicit call frames**: a
  `Frame` names its chunk, its instruction pointer, the base of its slots in one
  shared slot stack, its `this` and its closure, and **a call to a compiled
  function pushes a frame** in the same loop — function declarations and
  anonymous function and arrow expressions compile into chunks of their own,
  `return` pops the frame and leaves the value on the caller's operand stack
  (`tests/bytecode.rs::a_call_pushes_a_frame_and_recursion_stays_in_the_loop`
  pins a five-frame recursion). A body that builds a nested function, a named
  function expression, `arguments`, an arrow that reads `this`, an async or
  generator body keeps its whole program on the walker, because each of those
  needs a binding or a coroutine the compiled frame does not provide. Modules
  (`run_module_source`) still enter through the walker, so most suite scripts
  still walk. `bytecode::compile` answers an `Rc<Chunk>`: the compiler and the
  run share one allocation, a function body's chunk is shared the same way
  through `Chunk::functions`, and `Chunk` is deliberately not `Clone`, so a run
  cannot copy instructions. The
  trailing pure read after the microtask drain is re-run from the chunk's
  recorded `trailing_read` instruction, in the same slots, which is what keeps
  `var t = 'abc'; t.length` answering `3` under both engines
  (`tests/bytecode.rs::the_trailing_read_is_re_run_after_the_drain_in_slot_mode`).
  A program that declares or creates a function
  keeps its top-level bindings in the global environment, because that is the
  scope the callee captures, and a closure is built by the walker's own function
  literal (`MakeClosure`), so its identity, `this` and parameters are the
  walker's. Otherwise locals live in one flat frame per program, and that frame
  is not a traced root set, so ADR 0042 step 2 is partial. **No speed number is claimed**: a dated run in
  `docs/performance/speedometer-run.md` would have to come with it.
- **No JIT**; an inline cache and a profiler exist and are
  tested (`tests/m9.rs::ic_miss_then_hit`, `tests/m9.rs::profiler_counts_work`). The cache
  keys on `Object::uid` and the write `version`, never on the object's address:
  a recycled address aliased a dead object (same key, same version 0) and served
  its property, which is how two consecutive `e.name` reads in an observer
  callback returned the first error's name
  (`tests/object_model.rs::a_member_read_does_not_hit_a_recycled_object_address`).
- No site isolation inside the renderer; the process boundary is described in
  ADR 0010.
