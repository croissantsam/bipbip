# 0072 — The formatting library leaves the interpreter

Status: accepted (2026-12-11). Implemented: `swiftforge-js-intl` is 1 291 lines with private modules and one root surface. The collector followed in ADR 0074.

## Context

ADR 0053 moved the JavaScript front end and the RegExp engine out of
`swiftforge-js` and named the residual: 7 401 lines over rule 8, paid by three
moves. The execution plan (`docs/plans/execution-step-2-heap.md` §10) measured
this family as the one that needs no trait: "pure functions over strings and
numbers; the `Intl` global's installation shim stays in `swiftforge-js`".

On 2026-12-11 `swiftforge-js` was 28 373 lines. `runtime/builtins/intl.rs` was
853 lines, but only its `Value` plumbing needs the interpreter: option bags,
constructor objects and native closures. The formatters below them read strings
and numbers. `runtime/dates.rs` (257) and `runtime/timezone.rs` (161) had no
`Value` at all, and the percent/base64 half of `runtime/codecs.rs` was pure.

## Decision

**A leaf crate leaves, and the edge points one way:**

| Crate | Lines | What it owns in one line | Its dependencies |
| --- | --- | --- | --- |
| `swiftforge-js-intl` | 1 291 | The pure formatting behind the built-ins: the civil calendar, the IANA zone table, percent and base64 codecs, collation, and number and date formatting | none |

`swiftforge-js` → `swiftforge-js-intl`. The new crate names no workspace crate,
so a formatting change cannot reach the interpreter and the interpreter remains
the only caller.

**What moved.** `runtime/dates.rs` and `runtime/timezone.rs` whole, with the
zone test; the pure half of `runtime/codecs.rs`; and the formatters out of
`runtime/builtins/intl.rs` — `collate`, `format_number` and `format_parts`,
with `NumberSpec`, `DateSpec` and `Lang` as the crate's option types, plus their
tests.

**What stayed.** `install_intl`, the option readers, the constructor objects,
the native closures and `time_value`/`now_ms`, because each one reads a `Value`
or the interpreter. `Date`'s binding in `runtime/builtins/date.rs` did not
change.

**The old paths stay.** `runtime/dates.rs` and `runtime/timezone.rs` are now
one-line re-export shims, so every `crate::runtime::…` path the interpreter
uses still resolves, and `runtime/codecs.rs` re-exports the moved codecs beside
the call-stack methods that stay.

**No behaviour changed.** The one signature that had to move is
`format_parts`: a formatter now answers `Option`, and the two call sites in
`install_intl` turn `None` into the same `RangeError: Invalid time value` the
old `Error` carried. Every test assertion is unchanged.

## Consequences

- `swiftforge-js` is **26 077** lines after the moves that followed this one
  (ADR 0074 moved the collector, ADR 0075 the text helpers), down from 28 373;
  the residual against rule 8 is **6 077** and is named here rather than hidden. The remaining moves from
  ADR 0053 each need a trait, because the generators and the builtins reach the
  interpreter.
- `swiftforge-js-intl` is 1 291 lines over 7 files; the largest is
  `date_format.rs` at 351, so rule 6 holds.
- Tests: `cargo test -p swiftforge-js-intl` runs 9 unit tests, all pass;
  `cargo test -p swiftforge-js` passes; `cargo check --workspace` passes. No
  assertion, `#[ignore]` or skip was added.
- A reader looking for `Intl` formatting starts at
  `rust/crates/swiftforge-js-intl/src/date_format.rs`; the install shim stays
  at `rust/crates/swiftforge-js/src/runtime/builtins/intl.rs`.

## Alternatives

- **Two crates, `swiftforge-js-dates` and `swiftforge-js-intl`.** One family,
  one edge: the date formatter reads the calendar and the zone table, and
  splitting 1 291 lines twice would add a dependency for no separate owner.
- **Move all of `intl.rs`.** It is `impl Interpreter` and builds `Value`
  objects, so it would have to depend on `swiftforge-js` while
  `swiftforge-js` installs it — a cycle.
- **Move the value model and the collector instead.** ADR 0053 records why it
  is the graph itself: it carries `ast::Stmt`, the bytecode `Chunk`, `Env` and
  the `Interpreter` type in a native function, so the edge would cycle.
- **Keep the formatting in `swiftforge-js`.** Same lines, same crate, no answer
  to rule 8.
