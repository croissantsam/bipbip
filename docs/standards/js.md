# JavaScript support matrix

Status: a self-built, single-threaded **tree-walking interpreter** — not a
conformance claim. Every row below was checked against the implementation and
against a test that exercises it:

- ✅ — implemented, and a named test exercises it.
- ⚠️ — implemented (or partly), but **no dedicated test**; the note names the
  implementation and, where relevant, the probe that happens to use it.
- ❌ — not implemented, or a stub that does not behave.

Tests live in `swiftforge-js/tests/`, `swiftforge-webapi/tests/` and
`swiftforge-page/tests/`. Gaps are documented, never faked.

The front end (lexer, AST, parser) is `swiftforge-js-syntax` and the pattern
engine is `swiftforge-js-regex` (ADR 0053). `swiftforge-js` re-exports both at
their old paths, so a file this page names without a directory (`lexer.rs`,
`parser/postfix.rs`, `regex.rs`) lives in one of the first two crates.

## Conformance

test262, full suite, **2026-12-11**, checkout `a0d14da6`, run by the CI job
`test262 conformance run` on Linux: **12 706 of 53 998
files pass (23.5 %)**. 41 260 fail and 32 are `flags: [raw]`, which need the
`$262` host object (a second realm, `detachArrayBuffer`, concurrent agents) and
are counted apart, never as a pass. Every file has a verdict: 53 998 counted,
none skipped.

A repeat run of that commit and suite gave 12 704. The two files that moved are
timeouts under load, not wrong answers:
`Array/prototype/map/15.4.4.19-8-c-ii-1` and
`sm/TypedArray/set-same-buffer-different-source-target-types` hit the 10 s
watchdog in the second run. So the number moves by a file or two between runs,
and 23.5 % is its stable shape.

A file passes only when every mode it allows passes: sloppy, then
`"use strict";` when the file allows both, `onlyStrict` strict only, `noStrict`
sloppy only, `flags: [module]` as a module. The runner loads the real harness —
`harness/assert.js` and `harness/sta.js`, `doneprintHandle.js` for
`flags: [async]` so `print` and `$DONE` work, then the file's own `includes` —
and resolves `./name_FIXTURE.js` to the file next to the test.

| How the failures ended | Files |
|---|---|
| error text names no constructor (`assert` says what failed) | 18 934 |
| did not parse (`SyntaxError`) | 8 347 |
| `ReferenceError` | 5 284 |
| `TypeError` | 4 534 |
| `negative:` threw in the wrong phase or of the wrong type | 3 305 |
| `$DONE` never called (`flags: [async]`) | 733 |

The largest single parse cause was the BigInt literal: 4 238 failures ended
with `token Identifier("n")`. **BigInt landed after that run** (2026-12-11,
ADR 0067, `tests/bigint.rs`), so those files parse and the percentage above is
the one taken before it; no new run is claimed here. The other large parse
cause is unchanged: 924 failures ended on `unexpected char: #`, a private class
field. The largest declared features among the failures are `Temporal` 6 774
(not implemented), `async-iteration` 4 593, `destructuring-binding` 4 580,
`class` 3 823, `generators` 2 974, `TypedArray` 2 343, `class-fields-public`
2 016, `Symbol.iterator` 1 701 and `BigInt` 1 503.

Read the number for what it is. A `negative:` file whose error text names no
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
