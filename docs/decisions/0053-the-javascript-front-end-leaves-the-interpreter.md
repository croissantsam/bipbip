# 0053 — The JavaScript front end and its pattern engine leave the interpreter

Status: accepted (2026-12-11); the front end and the pattern engine moved as decided. The formatting family followed in ADR 0072, leaving `swiftforge-js` at 27 450 lines (7 450 over rule 8).

## Context

AGENTS.md rule 8 caps a crate at 20 000 lines. `swiftforge-js` was 32 063
(`src/` 25 521, `tests/` 6 542) — the largest crate in the workspace and 60 %
over the cap. Rule 7 already made the crate one family (a JavaScript engine),
so the cap could not be met by renaming the rows: a piece had to leave with a
one-way edge, the way canvas, WebAssembly, IndexedDB, OPFS, Cache Storage, Web
Audio, media and selection left `swiftforge-webapi` (ADRs 0047, 0048, 0049,
0052, 0051).

Two measurements decided the cut.

**The bytecode tier is not the piece that can leave.** `runtime/bytecode` is
1 762 lines, but it is not a module with its own state: `bytecode/vm.rs` is
`impl<'a> Interpreter<'a>`, it reads `crate::runtime::{Env, Interpreter}`,
`crate::value::{Value, Function, apply_unary, to_property_key}` and
`crate::runtime::objects::unboxed`, and `swiftforge-js` calls it from
`runtime/exec.rs`'s `run_program` (`bytecode::compile(program)`). The value model
holds both directions of the graph too: `Function::User` carries
`Rc<Vec<crate::ast::Stmt>>` and `Function::Bytecode` carries
`Rc<crate::runtime::bytecode::Chunk>` (`value.rs:379`–`395`). A
`swiftforge-js-bytecode` crate would therefore have to depend on
`swiftforge-js` for `Interpreter`, `Env` and `Value` while `swiftforge-js` calls
it, which Cargo refuses as a cycle. The only inversion is an install hook of the
`swiftforge_wasm::install` shape, and that moves the normal path: `run` would
use the VM only when a host installed the tier, so `tests/bytecode.rs`
(`run_takes_the_vm_for_a_program_in_the_subset`,
`a_call_pushes_a_frame_and_recursion_stays_in_the_loop`) would have to change.
And moving 1 762 lines alone would leave the crate at 30 301, still over.
So the tier stays where it runs.

**The front end is the big piece that can leave with no trait.** `lexer.rs` 730,
`ast.rs` 301, `parser.rs` 62, `parser/` 2 877 and `error.rs` 42 — 4 012 lines —
read source text and answer a `Program`; outside that set they import only
`crate::error`, which moves with them. The RegExp engine (`regex.rs`, 658) has
no `use` at all: it compiles a pattern and matches text, and reads no value and
no host.

## Decision

**Two leaf crates leave `swiftforge-js`, and the edge points one way:**

| Crate | Lines | What it owns in one line | Its dependencies |
| --- | --- | --- | --- |
| `swiftforge-js-syntax` | 4 026 | The JavaScript front end: lexer, AST and recursive-descent parser | none |
| `swiftforge-js-regex` | 658 | The JavaScript RegExp engine: pattern compile, backtracking match, captures and lookaround | none |

`swiftforge-js` → `swiftforge-js-syntax` and `swiftforge-js` →
`swiftforge-js-regex`. Neither new crate names another workspace crate, so the
compiler holds the edge: a lexer change cannot reach the interpreter, and the
interpreter remains the only caller of both.

**The old paths stay.** `swiftforge-js/src/lib.rs` re-exports `ast`, `error`,
`lexer` and `parser` from the syntax crate and the pattern engine as `regex`, so
`swiftforge_js::parse`, `swiftforge_js::ast::Program`, `swiftforge_js::Error` and
every internal `crate::ast::…` / `crate::error::…` / `crate::regex::…` path still
resolve. The one consumer outside the crate that names a moved path
(`swiftforge_js::ast::Program`, in `swiftforge-webapi/src/eventloop.rs`) did not
change.

**Nothing changed behaviour.** The move is `git mv` of 11 files; no body, no
signature and no test assertion was edited. The only new code is two crate
roots (`lib.rs`, 14 and 0 lines of logic) and two manifests.

## What stayed, and the arithmetic that closes the cap

After the move `swiftforge-js` is **27 401** lines (`src/` 20 859 + `tests/`
6 542), so rule 8 is still broken, by **7 401** lines. The rest cannot leave the
same way, because each of these families needs the interpreter itself:

| Family | Lines | Why it cannot leave without a trait |
| --- | --- | --- |
| `runtime/builtins` | 4 578 | `Interpreter::install_globals` installs it, and every constructor is `impl Interpreter`; a native function is `NativeFn = Box<dyn Fn(&mut Interpreter, …)>` (`value.rs:413`) |
| `runtime/generator` | 2 505 | drives `eval_stmt`/`eval_expr` on the interpreter, one resumption at a time |
| `runtime/gc` | 1 737 | walks `Env`, `Value` and `Chunk`, and is reached from `gc_safepoint` on every tick |
| `runtime/bytecode` | 1 762 | `impl Interpreter`, see Context |

27 401 − 4 578 = 22 823; − 2 505 = 20 318; − 1 737 = 18 581. The cap therefore
needs three more moves, each behind a `Host`-shaped trait the family declares
and `swiftforge-js` implements (the ADR 0048 recipe), and each is its own change
with its own tests. The front end is the part that needs no trait, which is why
it goes first.

## Consequences

- The interpreter crate is 27 401 lines, down from 32 063; the residual against
  rule 8 is 7 401 and is named here rather than hidden.
- The tests did not move and did not change: `cargo test -p swiftforge-js`
  reports 311 passed, 0 failed over 27 test binaries, and
  `cargo test --workspace --no-fail-fast` passed with no failure. No assertion,
  no `#[ignore]` and no skip was added.
- The largest file in the new crates is `parser/stmt.rs` at 731 lines, so rule 6
  holds without a split.
- A reader looking for the parser starts at
  `rust/crates/swiftforge-js-syntax/src/parser.rs`, and the map row now says so.
- `docs/architecture/overview.md` and `docs/standards/js.md` name the two new
  crates.

## Alternatives

- **Move the bytecode tier alone (1 762 lines).** It needs the install hook, so
  the normal path and `tests/bytecode.rs` change, and the crate stays at 30 301.
- **Move the value model down.** `value.rs` holds `Env`, `ast::Stmt` and
  `bytecode::Chunk`, so it is the graph itself, not a leaf.
- **Move the tests into per-family test crates.** Every test drives `parse` and
  `run`; they are this crate's own coverage, and moving them would trade a line
  count for a doc-test-free placeholder crate.
- **Keep the front end as a `#[cfg]` module.** Same lines, same crate, no answer
  to rule 8.
