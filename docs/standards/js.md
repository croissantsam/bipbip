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
The first batch of early errors — assignment targets and class elements —
took the same local run to **13 561 of 53 998 (25.1 %)**: 620 files gained,
5 lost to the 10-second timeout on a busy machine and none to a behaviour
change, and `negative: parse` failures fell from 3 262 to 2 808. The second
batch — parameter rules (`...rest` last, duplicate names, `"use strict"` in a
non-simple list, `eval`/`arguments`) and strict directives (`with`, `delete
name`, legacy octal literal and escape, `eval`/`arguments` as a target) —
took it to **13 996 of 53 998 (25.9 %)**: 435 files gained and none of the
13 561 passes failed, and `negative: parse` failures fell from 2 808 to
2 390. The same day's runner fix reads the block form of `flags:`,
`includes:` and `features:` (`- noStrict` on its own line), which the
`staging/sm` files use; the 15 files it runs in the wrong mode now pass
again. The third batch — contextual `await`, `yield` and `super` — took it to
**14 338 of 53 998 (26.6 %)**: 342 files gained and none of the 13 996 passes
failed; the 13 files that dropped in this run all ended in the 10-second
timeout and pass when run alone. `negative: parse` failures fell from 2 390
to 2 055. The fourth batch — strict `eval`/`arguments` bindings outside a
parameter list, and the RegExp literal early errors (unknown or repeated
flags, unbalanced group or class, a quantifier with nothing to repeat,
`{n,m}` out of order under `u`/`v`, an invalid or duplicate group name) — took
it to **14 405 of 53 998 (26.7 %)**: 67 files gained and no pass lost to a
behaviour change; the three files down in that run spend 3.2 s to 7.1 s of CPU
and the 10-second wall-clock timeout caught them on a loaded machine.
`negative: parse` failures fell from 2 055 to 2 009. The fifth batch is grammar:
a rest that is itself an array or object pattern, a bare pattern in a `for`
head (`for ([a] of …)`), a numeric or computed key after `get`/`set`/`async`
(`async *` included), and `import.defer`/`import.source`. It took the run to
**15 106 of 53 998 (28.0 %)**: 701 files gained and none of the 14 405 passes
failed, and `negative: parse` failures fell from 2 009 to 1 773. The first
result of that batch lost 144 passes — negative tests for `new import.…`, a
rest with a comma, and escaped reserved words — so those rules were added back
as named tests before the published run.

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
private names) and the 2 390 early errors a `negative: parse` file expects
but the parser still accepts. The largest declared features among the failures are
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
