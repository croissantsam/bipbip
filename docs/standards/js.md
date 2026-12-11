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
