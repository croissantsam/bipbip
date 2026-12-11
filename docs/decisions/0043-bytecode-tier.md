# 0043 — A bytecode tier for the pure computational subset, all-or-nothing per program

Status: accepted (2026-12-10). The tier exists and is tested. Since ADR 0050 step 1,
`Interpreter::run_program` runs it for every program the compiler accepts and the
tree walker for the rest, so the two engines must answer the same value for every
program both accept; the walker still runs modules and the constructs the compiler
refuses.

## Context

ADR 0042 lists bytecode as step 2 of the runtime plan, and states why it comes
before a heap: a tracing collector needs visible roots, and the tree walker has
none. It also names the cost the tier is meant to remove: the evaluator re-walks
the AST on every evaluation, so a loop body pays a `match` on the node kind per
statement and per operator (`runtime/eval.rs`, `runtime/exec.rs`).

Two shapes of engine were possible:

- Compile a program and fall back to the tree walker **per node** or per
  statement when a construct is unsupported. Cheap to write, and it splits one
  program between two engines. Every later change would have to prove that both
  halves still agree on ordering, scope and error positions.
- Compile the **whole program or nothing**. One program is always run by exactly
  one engine, so there is no mixed semantics to keep in step, and a `Some` answer
  from the compiler is a proof that the tier can run that program.

## Decision

1. **Compilation is all-or-nothing per program.** `bytecode::compile` answers
   `None` as soon as one node is outside the subset, and the caller keeps the
   program on the tree walker. The subset is: primitive literals, identifiers,
   unary operators except `delete`, binary operators except `in`/`instanceof`,
   `&&`/`||`/`??`, the conditional and comma operators, `=` and the arithmetic
   compound assignments, `var`/`let`/`const`, `if`/`else`, `while`, `do-while`,
   `for` (already desugared by the parser), blocks, and unlabeled
   `break`/`continue`. Everything else — a call, member access, an object,
   array or function literal, `new`, `try`, `switch`, a label, a loop form that
   needs an iterator, a module, a generator, `await`/`yield` — refuses the whole
   program.
2. **The tree walker is the oracle, and agreement is by construction.** An
   operator, a name lookup and the error text go through the walker's own
   helpers (`Interpreter::add_values`, `binary_values`, `eval_ident`,
   `to_number_primitive`), so only control flow is new. A missing global raises
   the same `ReferenceError` with the same offset, because both ask
   `eval_ident`. `tests/bytecode.rs` runs a corpus through both engines and pins
   each expected value, so a corpus that both answer `undefined` cannot look like
   agreement, and a second test compares the two error messages byte for byte.
3. **The frame is a flat slot vector, and that is a limit, not a design.** Locals
   live in `Vec<Value>` slots owned by the run, not in an explicit traced frame
   with a root set. Two facts follow and are stated in the module docs: two
   iterations of a loop share a slot (invisible only because the subset cannot
   create a closure), and a value in a slot is an ordinary reference-counted
   value, so this does **not** yet give ADR 0042 step 2 its visible roots.
   Step 2 therefore stays partial.
4. **The tier is opt-in.** `Interpreter::run_bytecode(&Chunk)` is the entry
   point; `run` keeps using the tree walker until the tier covers calls and
   member access. Nothing in the page path calls it, so no page behaviour
   depends on this change.
5. **The watchdog granularity matches the walker.** The VM ticks per
   instruction, as the walker ticks per node, so a runaway program is stopped by
   the same limit under either engine.

## Consequences

- **Good.** There is one semantics, not two, and a compiler refusal is
  observable and testable (`an_unsupported_construct_keeps_the_whole_program_on_the_tree_walker`).
  The subset covers the loop-and-arithmetic shape that dominates the walker's
  cost, and the oracle tests make a divergence a test failure rather than a page
  that behaves differently after a performance change.
- **Cost.** Coverage is small: any real script calls something, so almost no
  page script uses the tier today. The compiler and VM are a second code path to
  maintain. The slot frame cannot host closures, which is why the subset refuses
  them.
- **What it does not prove.** No speed claim is made. The tier was added without
  a Speedometer comparison, so the plan's per-step budget for step 2 is neither
  met nor measured.
- **Next.** Calls, member access and closures in the subset turn the tier into
  `run`'s path; an explicit frame with a `RootSet` is what unblocks ADR 0042
  step 3 (a tracing heap). Until then, `docs/standards/js.md` reports the tier as
  partial.

## References

- ADR 0042 — `docs/decisions/0042-garbage-collection.md`, step 2.
- `rust/crates/swiftforge-js/src/runtime/bytecode/{mod,compiler,vm}.rs`.
- `rust/crates/swiftforge-js/tests/bytecode.rs`.
- `docs/standards/js.md` — the row that carries the limit.
