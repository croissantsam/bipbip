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
same script on macOS (6 jobs, 5 min, debug build): **13 100 of 53 998 files
pass (24.3 %)**. 40 898 fail and 32 are `flags: [raw]`, which the runner does
not run yet and counts apart, never as a pass. Every file has a verdict:
53 998 counted, none skipped. The same suite before the numeric-separator and
`globalThis` fixes gave 12 946 (24.0 %). The CI job `test262 conformance run`
ran the branch with those fixes on 2026-12-12 (run `48923009540`, test262
`022c08cb`, 53 999 files): **13 095 (24.3 %)**, 40 872 fail, 32 `raw`, 0 not
run. Its last score on the default branch was 12 706 (23.5 %) on 2026-12-11.

A file passes only when every mode it allows passes: sloppy, then
`"use strict";` when the file allows both, `onlyStrict` strict only, `noStrict`
sloppy only, `flags: [module]` as a module. The runner loads the real harness —
`harness/assert.js` and `harness/sta.js`, `doneprintHandle.js` for
`flags: [async]` so `print` and `$DONE` work, then the file's own `includes` —
and resolves `./name_FIXTURE.js` to the file next to the test.

| How the failures ended | Files |
|---|---|
| assertion failed (the engine ran, the behaviour was wrong) | 20 369 |
| did not parse (`SyntaxError`) | 3 691 |
| `ReferenceError` | 7 982 |
| `TypeError` | 4 689 |
| `negative:` threw in the wrong phase or of the wrong type | 3 260 |
| `$DONE` never called (`flags: [async]`) | 733 |

The numeric separator inside a BigInt literal no longer stops a run: the
2 819 files that ended in `harness/temporalHelpers.js` now reach their own
body, and no failure names `globalThis` any more (it was 489). The parse
count fell from 6 973 to 3 691, and most of those files now fail on
`Temporal` being absent, which is why `ReferenceError` rose from 5 292 to
7 982. The two fixes are
`tests/bigint.rs::numeric_separators_are_allowed_in_a_bigint_literal` and
`tests/language.rs::global_this_names_the_global_object`. The largest
remaining parse causes are `unexpected char: #` (924: hashbang, escaped
private names) and the 3 260 early errors a `negative: parse` file expects
but the parser accepts. The largest declared features among the failures are
`Temporal` 6 774 (not implemented), `async-iteration` 4 594,
`destructuring-binding` 4 581, `class` 3 824, `generators` 2 963,
`TypedArray` 2 239, `class-fields-public` 2 016, `Symbol.iterator` 1 700 and
`Intl.Era-monthcode` 1 571.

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
