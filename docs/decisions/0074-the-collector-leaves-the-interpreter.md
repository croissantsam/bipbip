# 0074 — The collector leaves the interpreter behind a `GcNode` contract

Status: accepted (2026-12-11). Implemented: `swiftforge-js-gc` holds the registry, the pass, the prune and the knobs behind `GcNode`/`GcCell`, and the old paths resolve. Not done: `runtime/builtins` and `runtime/generator` stay in `swiftforge-js`; each needs its own trait and its own change.

## Context

ADR 0053 moved the front end and the RegExp engine out and named the residual.
ADR 0072 moved the formatting family and recorded `swiftforge-js` at 27 450
lines, 7 450 over rule 8. Other work since then added 577 lines, so the same
measurement before this move was **28 027** (`src/` 21 419 + `tests/` 6 608).

ADR 0053 listed `runtime/gc` (1 737 lines) among the families that "need the
interpreter itself": it walked `Env`, `Value` and `Chunk` and ran from
`gc_safepoint` on every tick. That is true of the *edges*, not of the collector:
a pass only needs two operations per container — the containers it holds, and
the ability to clear them. Everything else the collector does (the candidate
window, the count subtraction, the mark, the sweep order, the prune budget) is
arithmetic over numbers and addresses.

## Decision

**A leaf crate leaves behind a two-method contract:**

| Crate | Lines | What it owns in one line | Its dependencies |
| --- | --- | --- | --- |
| `swiftforge-js-gc` | 1 253 | The registry, the bounded trial-deletion pass, the prune and its knobs | none |

`swiftforge-js` → `swiftforge-js-gc`. The new crate names no workspace crate,
no `Value`, no `Env` and no interpreter, so a collector change cannot reach the
value model and the edge points one way.

**The contract.** `GcNode` is object-safe and is what the registry holds:

```rust
pub trait GcNode {
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize);
    fn clear(&self);
}
```

`GcCell` is the inner half for a container that lives in a `RefCell`, and a
blanket `impl<T: GcCell> GcNode for RefCell<T>` makes the cell a node. `NodeId`
(kind plus address) and `NodeKind` are the in-pass identity the pass already
had. An unreadable borrow still contributes no edge, which keeps its targets
rooted: the safe direction is unchanged.

**What moved.** The thread-local `Registry`, `collect`/`collect_slice` and the
pass, the prune and its stats, the environment knobs
(`SF_GC_SLICE`, `SF_GC_SWEEP`, `SF_GC_THRESHOLD`, `SF_GC_STRESS`, `SF_GC_STATS`,
`SF_GC_PASS_LOG`), `GcStats`, and the allocation funnel (`object`, `scope`,
`promise`, `function`).

**What stayed.** The `GcCell`/`GcNode` implementations in
`runtime/gc/nodes.rs` — the edges of an `Object`, a `Scope`, a `Promise` and a
`Function` are `Value` and `Env` — plus the `RootSet`, the root reporting and the
`SF_GC_ROOTS` probe, which are the interpreter's own state.

**The old paths stay.** `runtime/gc.rs` re-exports `GcStats`, `stats`,
`collect`, `collect_slice` and the knobs, so every `crate::runtime::gc::…` path
still resolves. `count-alloc` keeps its diagnostics: `Interpreter::new` installs
`alloc_count::calls` through `set_alloc_counter`, and a slow-pass log still
reports what one pass allocated.

**One signature changed.** `proto::push_fn_entry_values` now takes
`*const Function` instead of `&Rc<Function>`: a `GcNode` sees `&Function` and
not the `Rc` that owns it, and the table entry is keyed by the address either
way. No test assertion changed.

## Consequences

- `swiftforge-js` was **26 290** lines (`src/` 19 682 + `tests/` 6 608) right
after this move, down from 28 027; ADR 0075 then moved the text helpers and
  left **26 077** (6 077 over rule 8).
- The cap needs two more moves: `runtime/builtins` (4 578) and
  `runtime/generator` (2 505) leave 19 207 lines. The bytecode tier (1 762) is
  not a family that can leave without the VM's own work (ADR 0053).
- `swiftforge-js-gc` is 1 253 lines over 5 files; the largest is `lib.rs` at
  410, so rule 6 holds.
- Tests: `cargo test -p swiftforge-js` passes with no assertion changed; the 13
  tests of `tests/gc.rs` pass as they were, `cargo test -p swiftforge-js-intl`
  passes 9, and `cargo check -p swiftforge-js --examples` passes. The collector
  crate has no tests of its own: the GC tests stayed in the interpreter, where
  they exercise real `Value` graphs.
- A reader looking for the pass starts at
  `rust/crates/swiftforge-js-gc/src/pass.rs`; the edges it walks start at
  `rust/crates/swiftforge-js/src/runtime/gc/nodes.rs`.

## Alternatives

- **Move the generators next.** `runtime/generator` (2 505) stores
  `&mut Interpreter` inside resumable closures, so it needs a core type change
  before any edge can point away.
- **Move `runtime/builtins`.** Every constructor is `impl Interpreter` and
  `NativeFn = Box<dyn Fn(&mut Interpreter, …)>`; a builtin crate would depend on
  `swiftforge-js` while `swiftforge-js` installs it — a cycle.
- **Keep the collector in `swiftforge-js` with the trait inside the crate.**
  Same lines, same crate, and the cap stays broken by 8 027.
