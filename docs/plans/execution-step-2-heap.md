# Step 2 of the execution-model rewrite: a heap, and a `Value` that is a handle

Status: plan, not a claim. Nothing in this file is implemented. Measured numbers
carry their command; computed ones say so.

Scope: ADR 0050 step 2, plus the step 1 claims it depends on. ADR 0050 is
accepted and is not rewritten here; where this plan departs from it, the
departure is named and the ADR that would supersede the clause is listed.

## 0. Why this file exists

ADR 0050 says step 2 is "not started" and says what it is: move containers out of
`Rc<RefCell<Object>>` into an arena, `ObjId(u32)`, a free list, `Value` at 16
bytes with tagged integers, and declare the `RootSet`. It does not say how a tree
that builds 338 `Value::Object` values compiles at every commit of the move, and
it does not say what happens to the reference count that presently roots every
temporary in a Rust local.

Those two questions decide whether step 2 is a month or a rewrite, so this plan
answers them first and turns the rest into a file-by-file sequence.

## 1. Step 1, verified against the code

ADR 0050's step 1 paragraph is the premise of step 2 ("a closure captures an
environment record only when it outlives its frame", "the frame is an explicit
root set"). Each claim is checked against the tree as it is today
(2026-12-11).

| # | Claim in ADR 0050 | What the code shows | Verdict |
|---|---|---|---|
| 1 | `run_program` runs the VM for every program the compiler accepts, the walker for the rest | `exec.rs:57-63`: `match compile(program) { Some(chunk) => self.run_chunk(&chunk)?, None => self.run_in(program, &env)? }` | **met** |
| 2 | The executor holds explicit `Frame`s (chunk, pc, slot base, `this`, closure) | `bytecode/vm.rs:28-34`, exactly those five fields | **met** |
| 3 | … on **one shared slot stack** | One `Vec<Value>` per `exec_chunk` call, and `push_call_frame` does `slots.resize(base + chunk.slots, …)` (`vm.rs:144`) so frames of one run share it. But every entry point allocates its own vector (`vm.rs:45`, `:67`, `:98`), and a compiled callee reached from the walker (`calls.rs:97` → `invoke_bytecode`) gets a new one. The operand `stack` is a local of `exec_chunk` (`vm.rs:180`), not an `Interpreter` field. | **partial** |
| 4 | A call to a compiled function pushes a frame in the loop instead of re-entering the walker | `Instr::Call` and `Instr::CallMember` both call `push_call_frame` (`vm.rs:337`, `:377`); the loop continues in the callee | **met** |
| 5 | … and `return` pops the frame, leaving the value on the caller's operand stack | `Instr::Return` (`vm.rs:419-426`) | **met** |
| 6 | Function declarations, anonymous functions and arrows compile into chunks of their own | `MakeFunction` (`vm.rs:397`) over `Chunk::functions`; the compiler emits them at `compiler.rs:721` and `:741` | **met** |
| 7 | Parameters bind to the leading slots | `push_call_frame` writes `slots[base + i] = arg`; `invoke_bytecode` writes `slots[i]` | **met** |
| 8 | Free names resolve through the closure the function was built in | `Frame.closure`, and `Instr::LoadGlobal` calls `eval_ident(…, &frames[top].closure)` | **met** |
| 9 | The trailing pure read after the microtask drain is re-run from the chunk, in the same slots | `run_chunk` `vm.rs:68-79`, gated by `chunk.trailing_read`; pinned by `tests/bytecode.rs::the_trailing_read_is_re_run_after_the_drain_in_slot_mode` | **met** |
| 10 | Modules stay on the walker | `modules.rs:113-137` parses and runs `exec_stmt` directly; `compile` is never asked | **met** (and this is the hole: most suite scripts are modules) |
| 11 | The compiler still refuses `new`, object/array literals, `try`, `switch`, classes, generators, `await`, labels, `for..in`/`for..of` | The subset in `compiler.rs` matches; pinned by `an_object_or_array_literal_keeps_the_program_on_the_tree_walker` and `an_unsupported_construct_keeps_the_whole_program_on_the_tree_walker` | **met** |
| 12 | Nested functions inside a compiled body keep the whole program on the walker | `compiler.rs:49`: `if builds_functions && has_nested_lexical(&program.body) { return None }`, with `has_nested_lexical` at `:202` | **met** |
| 13 | `arguments`, `this` in an arrow, named function expressions each keep the program on the walker | Same refusal table; `Function::User` carries `params` and the walker serves `arguments` | **met** |
| 14 | Stack traces do not yet name a VM frame | No `call_stack` reference in `vm.rs` or `compiler.rs`; `last_call_line`/`last_call_offset` are set (`vm.rs:331-333`) but no frame is pushed onto the walker's stack | **met** (a hole for step 2, see §7) |
| 15 | "the whole `swiftforge-js` (27 test binaries)" | `ls tests \| wc -l` = **25** | **drift** — the ADR's evidence line is stale by two |

Only claim 3 and the test-binary count fail. The step 1 gate, however, is not
open, because gate item "*`Interpreter::run` is the VM on the whole workspace
suite*" needs modules on the VM, and claim 10 says they are not.

**Consequence for step 2:** the walker still runs modules, `eval`, and every
program that touches `new`, a literal, `try`, a class or a generator. So Rust
stack frames in `eval.rs`, `exec.rs` and `member/` still hold live `Value`s at
every safepoint. That is the fact §3 has to answer.

## 2. What `Value` costs today

Measured with `rustc` on a mirror of the enum (`size_of`, 2026-12-11, aarch64):

| Type | Bytes | Why |
|---|---|---|
| `Value` | **32** | `Symbol(u64, Option<Rc<str>>)` is 24 bytes of payload, + 8 of tag, rounded to 8 |
| `Rc<str>` | 16 | fat pointer (address + length) |
| `Interpreter.ic` = `Option<(u64, String, u64, Value)>` | **72** | the single global inline cache, `runtime.rs:305` |

ADR 0050 asks for **16 bytes**. That number is unreachable while `String(Rc<str>)`
is a variant: a 16-byte `Value` has 8 bytes of tag and 8 of payload, and a fat
pointer does not fit in 8. So 16 bytes requires the string to become a handle
too (`StrId(u32)` into a string table). This plan therefore splits the size
claim from the storage move:

- **Step 2a** — objects, functions, scopes and promises become arena slots.
  `Value` is 16 bytes if and only if strings move in the same change; otherwise
  it is **24** (a `u32` tag plus 8 payload plus padding, strings still `Rc<str>`).
- **Step 2b** — strings become `StrId`, and a test asserts `size_of::<Value>() == 16`.

Reporting a 16-byte `Value` after 2a while `Rc<str>` is still inside it would be
a false number, and ADR 0050 rule "no claim without a run" forbids it.

## 3. The reference count is the root set, and step 2 removes it

This is the risk ADR 0050 states in one line ("a tracing heap with a wrong root
is a use-after-free") and that §1 turns into a concrete blocker.

Today every temporary is safe because it owns an `Rc`: a Rust local in
`exec_stmt`, a `Vec<Value>` in a builtin, a boxed `Microtask` closure. The cycle
collector's whole soundness argument rests on it — `gc.rs` subtracts only the
edges it read out of candidate slots, so anything else, including a Rust local,
counts as external and roots its target.

Replace `Rc<RefCell<Object>>` with `ObjId(u32)` and that mechanism disappears: a
Rust local now holds an index, which roots nothing. A collection at the next
safepoint frees the object under it, and the failure is silent — the suite
usually passes, because a freed slot is usually reused by an object of the same
shape.

Two ways out, and the order matters:

- **A. Keep a count.** `Value::clone` bumps a `u32 ext` field in the slot;
  `Drop` decrements it. Trial deletion is unchanged (`ext` replaces
  `Rc::strong_count`), a Rust local is still external, and no safepoint can free
  a live temporary. What step 2 buys is then locality and size (32 → 16/24
  bytes, one bump allocator instead of one `Rc` box per container, and the
  registry pruner and its ~10 ms libmalloc release deleted), not the removal of
  the count.
- **B. Remove the count.** Safe only when every live temporary is enumerable,
  i.e. when the walker no longer runs scripts and the frames are the only place
  a value can live. That is step 1's gate, and it is not open.

**Recommendation: A now, B as step 2c after step 1's gate.** ADR 0050 step 2 as
written implies B; this plan says B is not available yet, and a new ADR must say
so (number to be taken at the time, never reused) rather than let a use-after-free
sit under a green suite.

What A does **not** fix, stated so it is not read as a benefit: an allocation is
still a count bump, so `ADD`-heavy code keeps paying a non-atomic increment per
value copy. That cost only leaves with B.

## 4. The arena

```
ObjId(u32)          — index into one slab, never an address
Slot { kind: u8, ext: u32, gen: u16?, body: SlotBody }
SlotBody            — Object | Function | Scope | Promise (one union, one slab)
free: Vec<ObjId>    — LIFO, so a freed slot is reused by the next allocation of
                      the same size class and stays warm
```

**One slab, not four.** ADR 0050 says `ObjId(u32)` without saying how many
tables. Four tables (one per kind) make the live counters free and the collector
look like today's registry, but they cost a kind dispatch on every deref and they
lose the locality that is half the reason for an arena. One slab with a `kind`
byte keeps `gc_stats()`'s four numbers (`objects`, `functions`, `scopes`,
`promises`) as four counters in the arena header instead of four vectors.

**No generation number.** A generation (`gen: u16` beside the index, checked on
every deref) buys one thing: detecting a handle that outlived its slot. With
option A in §3 a handle outlives its slot only through a bug, and the check
costs 2 bytes per slot plus a compare on the hottest path in the engine. Where a
handle *does* cross a lifetime boundary today it is already a root — the host's
timer queue, listener records and observer registry hold `Value`, not an index
(`swiftforge-webapi/src/timers.rs:19`, `context.rs:209`, `observers.rs:105`) — so
the invariant "a live handle is reachable from a root" is what keeps it sound,
and it is exactly the invariant to test, not to paper over.

Two mitigations, both cheap, both in debug builds only:

- a magic word in `Slot` (`0x5346_534C_4F54`) that `deref` checks under
  `debug_assertions`; a freed slot is poisoned on free;
- `SF_GC_STRESS=1` (exists) plus a new `SF_GC_POISON=1` that clears every edge of
  a swept slot and fills the body with a NaN payload, so a read of a freed
  object is a panic rather than a plausible value.

A generation number becomes correct the day a handle must survive a free *by
design* — for example a worker that ships container references over `postMessage`
under `SharedArrayBuffer`. No such path exists, and `docs/standards/parity.md`
3.8 records Web Workers as absent. Record the condition, not the field.

## 5. The `Value` for step 2a

```
#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),          // stays unboxed; a tagged integer is step 4's business
    String(Rc<str>),      // 2a only; becomes StrId(u32) in 2b
    Symbol(u64, Option<Rc<str>>),  // becomes SymId in 2b
    Object(ObjRef),       // 8 bytes: arena id + index
    Function(ObjRef),
    Promise(ObjRef),
}
```

`ObjRef` is the bridge that makes the migration compile at every commit:

```
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ObjRef(u64);   // arena_id << 32 | index

impl ObjRef {
    pub fn borrow(&self) -> Ref<'_, Object>          // same surface as today
    pub fn borrow_mut(&self) -> RefMut<'_, Object>
}
```

The arena is reached through a thread-local map `arena_id → Arena`. That is not
elegance; it is the one design that lets 338 `Value::Object(o) … o.borrow()`
sites keep their shape, because `borrow()` needs no `&Interpreter`. The
interpreter is thread-confined (`docs/architecture/overview.md`, and `SFStatus`
7 refuses a wrong-thread call), so a thread-local arena cannot be shared across
threads by accident. It can be shared by two interpreters on one thread — which
the tree already does, and which `module_cache`'s doc comment calls out
("two documents on one thread") — so the arena carries its own id and each
`Interpreter` owns exactly one.

At the end of step 2c the arena moves into `Interpreter`, `ObjRef` becomes
`ObjId(u32)`, and the thread-local goes away. That is the last commit of the
step, and it is allowed to be a large diff: it deletes the bridge.

## 6. The root set, from the code

ADR 0050 names the roots as "global, operand stack, frames, microtasks, timers,
listeners, module cache, host wrappers". Here is where each one lives today, and
what the enabling condition is for a marking pass to see it.

| Root | Held by | Reachable today? |
|---|---|---|
| Global scope | `Interpreter.global: Env` (`runtime.rs:279`) | yes — `push_roots` (`runtime.rs:634`) |
| `this` | `Interpreter.this: Option<Value>` (`:281`) | yes |
| Module exports | `Interpreter.module_exports` (`:293`) | yes |
| Module cache | `module_cache: RefCell<HashMap<String, Value>>` (`:297`) | yes |
| Thrown values | `thrown_values: Vec<(String, Value)>` | yes |
| `new.target` | `new_target: Option<Value>` | yes |
| Built-in `eval` | `builtin_eval: Option<Value>` | yes |
| Inline cache | `ic: Option<(u64, String, u64, Value)>` (`:305`) | yes |
| Operand stack | local `stack: Vec<Value>` in `exec_chunk` (`vm.rs:180`) | **no** — a Rust local, external only because it owns an `Rc` |
| Locals | `slots: &mut Vec<Value>` (`vm.rs:45,67,98`) | **no** — same |
| Frames | `frames: Vec<Frame>` local to `exec_chunk` | **no** — same, and `Frame.this`/`Frame.closure` are the only enumerated candidates |
| Microtasks | `microtasks: VecDeque<Box<dyn FnOnce(&mut Interpreter)>>` (`:287`) | **no** — a closure's captures cannot be enumerated |
| Timers and rAF | `TimerQueue` (`swiftforge-webapi/src/timers.rs:19`) | **no** — `Value`s in a host struct |
| Listeners | `WebState` listener records (`context.rs:209`) | **no** |
| Observers | `ObserverRegistry` (`observers.rs:105`) | **no** |
| Native function captures | `Function::Native(NativeFn)` | **no** — opaque `Rc<dyn Fn>` |
| Generator state | `runtime/generator/` frames | **no** |

Eight of seventeen are enumerated. The nine that are not are roots *only because
they own an `Rc`*. Under option A (§3) that keeps working, because `ext` counts
them. Under option B they must all be enumerated first — which is why B is a
later step, and why the `RootSet` is today a list for a future marker and not a
safety mechanism.

Two consequences for the plan:

1. `Interpreter.roots` must be filled from the VM too: `push_roots` runs at a
   safepoint (`gc_safepoint`), and until the VM holds `slots`/`frames`/`stack` as
   fields (i.e. until step 2c) there is nothing to push for them.
2. `TimerQueue`, the listener table and `ObserverRegistry` need a
   `for_each_value` method before B. That is a change in `swiftforge-webapi`, so
   it is a cross-crate item and is listed in §9 as owned work, not an assumption.

## 7. The collector

Today (`runtime/gc.rs`): a thread-local `Registry` of four `Vec<Weak<…>>`, a
rotating cursor, a bounded prune on every 512 allocations, and trial deletion
that reads `Rc::strong_count` and subtracts internal edges.

Under the arena the registry disappears and is replaced by the slab:

- **Candidates** = occupied slots. The cursor becomes a slot index. The
  `prune`/`prune_recent`/`prune_tail`/`flush_spares` machinery and its 4 096-cap
  sweep are **deleted** — freeing a slot is a `free.push(id)`, and there is no
  `Weak` to outlive its container, which is what the whole prune exists for
  (measured cost of its absence: `docs/standards/gc.md`, "Churn").
- **External count** = `Slot.ext` (option A) instead of `Rc::strong_count`.
- **Edges** stay where they are: `sweep_object`/`sweep_scope`/`sweep_promise` and
  `proto::push_fn_entry_values` change from `Rc` fields to slot ids; the CSR flat
  edge buffer (`gc/pass.rs`) keeps its shape and its 36-allocation profile.
- **The safepoints** do not move: returning user call, microtask drain, end of
  run. `collection_due()` keeps its one-read contract.

Net line effect: the registry and prune code leaves (~250–350 lines), the arena
and slot code arrives (~1 100 in `heap/`, of which ~350 replaces the deleted
collector plumbing).

## 8. The sequence, green at every commit

Each commit compiles and passes `cargo test -p swiftforge-js -p
swiftforge-webapi -p swiftforge-page --no-fail-fast`. The bridge type is what
makes that possible: a kind moves in one commit, and the collector learns the new
storage in the same commit through a `match` on storage that is deleted with the
last kind.

| Commit | Change | Green because | Gate |
|---|---|---|---|
| 2.0 | `gc_probe` prints `size_of::<Value>()`, `size_of::<Object>()`, and the four live counts before and after a script | no engine change | the probe prints both numbers on `leak 1000` §2's table can be re-run |
| 2.1 | `heap/mod.rs`: `ObjId`, `Slot`, free list, `Arena`, `ObjRef`, thread-local map. Nothing allocates through it yet | new code, no call site | `tests/heap.rs::a_freed_slot_is_reused_before_the_slab_grows`, `::a_live_slot_is_never_handed_out_twice` |
| 2.2 | `Value::Object(ObjRef)`; `gc::object()` allocates in the arena; `Object` its own `SlotBody` | the 338 sites keep `borrow()`; the compiler lists the ~6 that build `Rc<RefCell<Object>>` by hand (2 outside the crate: `swiftforge-canvas`, `swiftforge-wasm`) | `tests/gc.rs::the_five_cycle_shapes_are_reclaimed`, `::the_counters_follow_the_leaking_program_liveness`; `gc_probe leak 100 000` RSS unchanged within noise |
| 2.3 | Functions → arena (`Value::Function(ObjRef)`); `Function::Bytecode.chunk: Rc<Chunk>` stays an `Rc` (a chunk is immutable, holds `Value` constants and AST nodes, and is not a container, so it cannot close a cycle) | one `match` arm in the collector | `tests/gc.rs::class_with_a_method_is_reclaimed` (function tables are edges) |
| 2.4 | Scopes → arena (`Env` = `ObjRef`); `Scope.parent` becomes an id | walker and VM both go through `Env`'s three methods | `tests/gc.rs::a_scope_reaching_itself_is_reclaimed` |
| 2.5 | Promises → arena | `Promise.reactions` edges become ids | `tests/gc.rs` promise shape, `tests/m4.rs` promise suite |
| 2.6 | Collector deletes `Registry`/`Weak`/prune; candidates are slots, `ext` replaces `strong_count` | trial deletion is the same algorithm | `SF_GC_STRESS=1` on the whole suite, `gc_probe pause 1000000` ≤ the 0.94 ms baseline in `gc.md` |
| 2.7 | Strings: `StrId`, string table, `Value` = 16 bytes; `Symbol` = `SymId` | one enum variant at a time: `String` first, then `Symbol` | `tests/value_size.rs::a_value_is_sixteen_bytes` (new), `tests/language.rs` unchanged |
| 2.8 | Arena moves into `Interpreter`; `ObjRef` → `ObjId(u32)`; thread-local deleted | the diff is mechanical | whole workspace suite |

2.6 is the one commit that can be large. If `Registry` cannot be deleted at 2.6
in one review, the collector keeps a `match` per kind for one more commit and
2.6 splits into four (one per kind) — the algorithm does not change either way,
so the gate is the same.

## 9. Files inside the file limit

| File | Lines (est.) | Holds |
|---|---|---|
| `src/heap/mod.rs` | 210 | `ObjId`, `ObjRef`, `Arena`, free list, alloc/deref, `SF_GC_POISON` poison-on-free |
| `src/heap/slot.rs` | 170 | `Slot`, `SlotBody`, magic word, `kind` accessors, the four live counters |
| `src/heap/strings.rs` | 190 | `StrId`, the string table, interning of property keys, its own sweep hook (2.7 only) |
| `src/heap/roots.rs` | 130 | `RootSet` moved from `gc.rs`, plus `for_each_value` for a marker |
| `src/runtime/gc/pass.rs` | 380 → **−60** | candidates read from the slab; `Registry` gone at 2.6 |
| `src/runtime/gc/prune.rs` | 210 → **deleted at 2.6** | the `Weak` sweep, which has no job once slots are owned |
| `src/runtime/gc/trace.rs` | 220 | `sweep_*` over slot ids |
| `src/runtime/bytecode/vm/mod.rs` | 150 | the three entry points (`run_bytecode`, `run_chunk`, `invoke_bytecode`) |
| `src/runtime/bytecode/vm/exec.rs` | 380 | `exec_chunk`, split out of today's 514-line `vm.rs` so the loop keeps room |
| `src/runtime/bytecode/vm/frame.rs` | 120 | `Frame`, `push_call_frame`, and the `call_stack` push that names a VM frame (§10, claim 14) |
| `src/value.rs` | 726 → **moves** | `Value`, `Object`, `Function`, `Promise`, `PropMap` |
| `src/runtime/shapes.rs` | — | **step 3**, not this one: ~400, replaces `props`/`getters`/`setters`/`order` |

`vm.rs` is 514 lines today. It is split in this step because the frame is where
the roots and the stack traces land, and that is ~250 lines of addition; growing
it to 760 would leave one more feature before the rule bites.

## 10. The crate limit, and the arithmetic that does not fit

`wc -l` on the crate today: **20 859 in `src/`**, **6 542 in `tests/`**, **27 401**
together. AGENTS.md rule 8 counts both against the limit in
`docs/engineering/rust-guidelines.md`, so the crate is **7 401 lines over** it
before step 2 adds anything, and step 2 adds about 1 100 in `heap/` and ~300
across `runtime.rs`, `member/` and `objects.rs`.

That makes step 2 the second ADR-level conflict in this plan: ADR 0050 says "no
new crate — all of this is the `swiftforge-js` family (ADR 0047)", and rule 8
says a crate over the limit must move a family out. The numbers say the family that
can leave is not the one ADR 0050 assumed would stay:

| Move | Lines out | Edge (one way) | Verdict |
|---|---|---|---|
| `swiftforge-js-values`: `value.rs` (726) + `heap/` (1 100) + `gc/` (1 091) + `tests/gc.rs` (465) | **3 382** | `swiftforge-js` → `swiftforge-js-values`; the value model owns no interpreter | **do it.** It is also the map row the crate needs: "the value model and the arena" is one family |
| `swiftforge-js-intl`: `builtins/intl.rs` (853) + `dates.rs` (257) + `timezone.rs` (161) + `codecs.rs` (105) | **1 376** | pure functions over strings and numbers; the `Intl` global's installation shim stays in `swiftforge-js` | **do it.** No interpreter reaches into these files |
| `url.rs` (476) → `swiftforge-origin`, which already normalises URLs | **476** | `swiftforge-js` → `swiftforge-origin` (exists) | **do it**, and delete one of the two parsers |
| Bytecode tier → `swiftforge-js-vm` | 1 762 + 296 | needs `eval_ident`, `add_values`, `call`, `get_member` → a `VmHost` trait the interpreter implements | **no, for now.** It adds a `match`-shaped indirection to the hottest loop of step 1 |
| Total available | **5 234** | | leaves **22 167** — still over |

So the honest conclusion is that **step 2 cannot be added to this crate while
rule 8 holds**, and no combination of the available moves fixes it: 7 401 over,
5 234 recoverable. The missing ~2 200 is the walker itself — `eval.rs` (743),
`exec.rs` (846) and the parts of `member/` (1 866) that step 1 deletes when the
VM covers modules, calls and literals. That is step 1's reward, and step 2 cannot
claim it early.

What the plan therefore requires, in order:

1. Move the three families (5 234 lines) in their own commits, each with its own
   `cargo test -p` run and a `docs/standards/` row that cites the new path.
2. Land 2.0–2.2 (arena, objects) at the limit + 400, which the three moves make
   room for; stop there if the count is still above the limit.
3. Land 2.3–2.8 only after step 1's gate closes and the walker's deletion brings
   the crate under the limit.

A new ADR is needed for clause 1 of ADR 0050's non-goals ("no new crate"), added
as "Superseded by" on that clause — never by editing the accepted text. The
`swiftforge-js-values` move also needs a row in the repository map and in
`docs/architecture/overview.md`.

## 11. Gates, in ADR 0050's style

| Step | Gate |
|---|---|
| 2.0 | `gc_probe leak 1000` prints `Value`/`Object` sizes and the four live counts; §2's table stops being a `rustc` measurement of a mirror and becomes the crate's own |
| 2.1 | `tests/heap.rs` pins free-slot reuse, single ownership of a slot, and the poison check under `SF_GC_POISON=1` |
| 2.2 | the whole `swiftforge-js` suite; `swiftforge-webapi` and `swiftforge-page` suites; `gc_probe leak 100 000` RSS within 5 % of the pre-change run; `gc_probe churn 1000000 12` no worse than the +8.2 MB in `gc.md` |
| 2.3–2.5 | each suite plus the collector shape test for that kind; `SF_GC_STRESS=1` on the full suite (every safepoint collects) |
| 2.6 | `gc_probe pause 1000000` ≤ 0.94 ms (the slice-20 000 baseline in `gc.md`); `SF_GC_STRESS=1` full suite; `gc_probe drop 1000000` clears in ≤ 80 000 allocations without the prune |
| 2.7 | `tests/value_size.rs::a_value_is_sixteen_bytes`; `gc_probe leak 100 000` RSS; the string-interning tests that exist for keys |
| 2.8 | whole workspace suite; `cargo test --workspace --doc` (the arena's doc comments change public items) |

No speedup is claimed anywhere in this plan. The only numbers it sets as gates
are the ones already measured in `docs/standards/gc.md` (0.94 ms bounded pass at
1 M live containers, +8.2 MB churn, 80 000 allocations for a 1 M drop) and the
`size_of` figures in §2. A Speedometer before/after belongs to step 1's gate,
not to this plan; `docs/performance/suite-stage-budget.md` is where the split it
would read comes from.

## 12. Top risks, ranked

1. **A missing root under a green suite.** Option A (§3) is the mitigation, and
   it is why the count stays. The failure mode without it is a use-after-free
   that tests do not see.
2. **The bridge type becomes permanent.** `ObjRef` with a thread-local arena is
   a migration tool. If 2.8 never lands, the engine keeps a TLS indirection on
   every property read — the opposite of the step's purpose. The last commit is
   part of the step, not an option.
3. **Two interpreters on one thread.** `module_cache`'s doc comment says a
   thread can run two documents. An arena per interpreter is the answer; a single
   thread-local arena would let one document's objects keep another's alive, and
   no test would notice.
4. **The line budget.** §10: the crate is over rule 8 today, and step 2 makes it
   worse unless the three moves land first.
5. **`Chunk` constants.** A `Chunk` holds `Vec<Value>` constants and AST nodes
   for `hoist`. Those become slot ids that the collector cannot see, because the
   chunk is not a container. Either the chunk's constants are enumerated as edges
   of the function that owns it (they are only reachable through it), or the
   chunk keeps owning `Rc`s. Decide it at 2.3 and write it down; today
   `gc/proto.rs` already treats a function's tables as edges, so the shape exists.

## References

- `docs/decisions/0050-execution-model-rewrite.md` — the five steps and the gates.
- `docs/decisions/0042-garbage-collection.md` — reference counting, the cycle
  collector, and steps 2–8.
- `docs/decisions/0043-bytecode-tier.md` — the tier and its all-or-nothing subset.
- `docs/engineering/rust-guidelines.md` — the file and crate limits this plan runs
  into (AGENTS.md rules 6, 7 and 8 point there).
- `docs/decisions/0047-a-crate-owns-one-family.md` — why a family moves out.
- `docs/standards/gc.md` — the measured baselines the gates read.
- `docs/performance/suite-stage-budget.md` — step 0's split, the only place a
  heap speedup could be read.
