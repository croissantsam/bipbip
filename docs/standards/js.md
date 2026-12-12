# JavaScript support matrix

Status: a self-built, single-threaded **tree-walking interpreter** — not a
conformance claim. Every row below was checked against the implementation and
against a test that exercises it:

- ✅ — implemented, and a named test exercises it.
- ⚠️ — implemented (or partly), but **no dedicated test**; the note names the
  implementation and, where relevant, the probe that happens to use it.
- ❌ — not implemented, or a stub that does not behave.

Tests live in `swiftforge-js/tests/`, `swiftforge-host-tests/tests/` and
`swiftforge-page/tests/`. Gaps are documented, never faked.

The front end (lexer, AST, parser) is `swiftforge-js-syntax` and the pattern
engine is `swiftforge-js-regex` (ADR 0053). `swiftforge-js` re-exports both at
their old paths, so a file this page names without a directory (`lexer.rs`,
`parser/postfix.rs`) lives in `swiftforge-js-syntax`, and the pattern engine is
one file, `swiftforge-js-regex/src/lib.rs`.

## Conformance

test262, full suite, **2026-12-12**, checkout `a0d14da6`, a local run of the
same script on macOS (6 jobs, 4 min, debug build): **12 946 of 53 998 files
pass (24.0 %)**. 41 020 fail and 32 are `flags: [raw]`, which the runner does
not run yet and counts apart, never as a pass. Every file has a verdict:
53 998 counted, none skipped. The CI job `test262 conformance run` last
published **12 706 (23.5 %)** for the same checkout on 2026-12-11, before
BigInt (ADR 0067) and the private-field parser work landed; the 2026-12-12
run is the current state, not a CI score. A repeat run of that commit and
suite gave 12 704, so the total moves by a file or two under load and a real
step is a large one.

A file passes only when every mode it allows passes: sloppy, then
`"use strict";` when the file allows both, `onlyStrict` strict only, `noStrict`
sloppy only, `flags: [module]` as a module. The runner loads the real harness —
`harness/assert.js` and `harness/sta.js`, `doneprintHandle.js` for
`flags: [async]` so `print` and `$DONE` work, then the file's own `includes` —
and resolves `./name_FIXTURE.js` to the file next to the test.

| How the failures ended | Files |
|---|---|
| assertion failed (the engine ran, the behaviour was wrong) | 19 919 |
| did not parse (`SyntaxError`) | 6 973 |
| `ReferenceError` | 5 292 |
| `TypeError` | 4 676 |
| `negative:` threw in the wrong phase or of the wrong type | 3 285 |
| `$DONE` never called (`flags: [async]`) | 733 |

The largest single parse cause is the numeric separator inside a BigInt
literal: 2 819 failures stop in `harness/temporalHelpers.js` on
`_000_000_000_000_000_000n`, so those Temporal and `Array.fromAsync` files
never run their own body. The next are `unexpected char: #` (918: hashbang,
escaped private names and decorators) and the 3 262 early errors a
`negative: parse` file expects but the parser accepts. The largest declared
features among the failures are `Temporal` 6 774 (not implemented),
`async-iteration` 4 594, `destructuring-binding` 4 581, `class` 3 824,
`generators` 2 963, `TypedArray` 2 239, `class-fields-public` 2 016,
`Symbol.iterator` 1 700 and `Intl.Era-monthcode` 1 571.

Read the number for what it is. The path from this score to 100 % is
`../plans/test262-100.md`; its phase 0 makes the measurement strict. A
`negative:` file whose error text names no
constructor passes on its phase alone, because the engine does not name one for
every throw. Each mode runs in its own interpreter, and a module file runs
once. The report with every gap comes from the `test262 conformance run` job in
`.github/workflows/ci.yml` and is attached to that run as `test262-report`; the
job keeps the `.tsv` of raw verdicts beside it. The suite runs in CI only,
because one process per file makes a laptop unusable; `scripts/run-test262.sh`
refuses to start locally. No speed claim comes with it.

## Sections

A row belongs in the area file, not here. Keep the area file true in the same
change as the code.

| Area | File |
| --- | --- |
| Language: syntax, operators, classes, generators | `js/language.md` |
| Built-ins: `Object`, `Array`, `JSON`, `Date`, `Promise` and the rest | `js/builtins.md` |
| Host objects (Web API): DOM bindings, events, `fetch`, storage, canvas | `js/host-objects.md` |
| Execution model: tasks, microtasks, frames, limits, GC interaction | `js/execution-model.md` |
| Reproducing: the test commands and the test262 run | `js/reproducing.md` |
